//! WS-6 Phase B review fixes, each through the real platform path: keys
//! are real X key events (XTEST), window switches are real X focus changes,
//! and accessibility is read and driven over AT-SPI.

use crate::harness::{self, Case};
use aluminium_core::headless::HeadlessUi;
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::{Event, HeuristicMeasurer, WidgetId, WidgetKind, WindowId};
use aluminium_gtk::GtkTestDriver;
use gtk4::prelude::*;
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

const SETTLE: Duration = Duration::from_millis(400);
const MAIN: WindowId = WindowId(1);

pub const CASES: &[Case] = &[
    (
        "return_during_ime_composition_commits_it_and_nothing_else",
        return_during_ime_composition_commits_it_and_nothing_else,
    ),
    (
        "a_clickable_surface_offers_a_press_action",
        a_clickable_surface_offers_a_press_action,
    ),
    (
        "an_a11y_hidden_widget_can_be_revealed_and_hidden_again",
        an_a11y_hidden_widget_can_be_revealed_and_hidden_again,
    ),
    (
        "an_announcement_is_read_out_and_status_is_gtks_status_role",
        an_announcement_is_read_out_and_status_is_gtks_status_role,
    ),
    (
        "the_a11y_tree_reads_while_a_fast_timer_runs",
        the_a11y_tree_reads_while_a_fast_timer_runs,
    ),
    (
        "switching_windows_moves_the_reported_focus",
        switching_windows_moves_the_reported_focus,
    ),
    (
        "return_commits_a_typed_number_without_a_default_button",
        return_commits_a_typed_number_without_a_default_button,
    ),
    (
        "return_commits_a_typed_number_before_the_default_button",
        return_commits_a_typed_number_before_the_default_button,
    ),
    (
        "intrinsic_widths_are_at_least_the_gtk_minimum",
        intrinsic_widths_are_at_least_the_gtk_minimum,
    ),
    (
        "a11y_values_and_disabled_text_areas_equal_headless",
        a11y_values_and_disabled_text_areas_equal_headless,
    ),
    (
        "a_disabled_control_refuses_every_accessibility_write",
        a_disabled_control_refuses_every_accessibility_write,
    ),
    (
        "a_line_limit_without_truncation_clips_after_its_last_line",
        a_line_limit_without_truncation_clips_after_its_last_line,
    ),
    (
        "a_reorder_moves_the_window_default_widget",
        a_reorder_moves_the_window_default_widget,
    ),
    (
        "holding_timers_holds_the_marquee",
        holding_timers_holds_the_marquee,
    ),
    (
        "holding_timers_stops_a_marquee_already_moving",
        holding_timers_stops_a_marquee_already_moving,
    ),
    (
        "holding_timers_hides_overlay_scroll_bars",
        holding_timers_hides_overlay_scroll_bars,
    ),
    (
        "indeterminate_and_window_scale_read_back",
        indeterminate_and_window_scale_read_back,
    ),
    (
        "accessibility_finds_windows_by_identity_not_title",
        accessibility_finds_windows_by_identity_not_title,
    ),
];

fn boot(app: App) -> GtkTestDriver {
    let mut driver = GtkTestDriver::new(app).expect("GTK test driver");
    driver.pump(SETTLE);
    driver
}

fn text_of(driver: &GtkTestDriver, id: WidgetId) -> String {
    driver.snapshot(id).and_then(|s| s.text).unwrap_or_default()
}

fn find_text(driver: &GtkTestDriver, text: &str) -> WidgetId {
    driver
        .widgets()
        .into_iter()
        .find(|(id, _)| text_of(driver, *id) == text)
        .unwrap_or_else(|| panic!("no widget with text {text:?}"))
        .0
}

fn only(driver: &GtkTestDriver, kind: WidgetKind) -> WidgetId {
    let all: Vec<WidgetId> = driver
        .widgets()
        .into_iter()
        .filter(|(_, k)| *k == kind)
        .map(|(id, _)| id)
        .collect();
    assert_eq!(all.len(), 1, "one {kind:?}");
    all[0]
}

fn press(driver: &mut GtkTestDriver, key: Key, modifiers: Modifiers) {
    driver.key_press(MAIN, key, modifiers);
    driver.pump(SETTLE);
}

fn clicks(driver: &GtkTestDriver) -> Vec<WidgetId> {
    driver
        .events()
        .into_iter()
        .filter_map(|e| match e {
            Event::Clicked { id } => Some(id),
            _ => None,
        })
        .collect()
}

fn focus_reports(driver: &GtkTestDriver) -> Vec<(WidgetId, bool)> {
    driver
        .events()
        .into_iter()
        .filter_map(|e| match e {
            Event::FocusChanged { id, focused } => Some((id, focused)),
            _ => None,
        })
        .collect()
}

/// GTK's own input method (`GtkIMContextSimple`) composes Ctrl+Shift+U and
/// hex digits into preedit text. Return then belongs to the input method:
/// it commits "a", and neither submits the field nor clicks the default
/// button. The next Return does both.
fn return_during_ime_composition_commits_it_and_nothing_else() {
    let mut driver = boot(App::new().window(Window::new("IME", || {
        Column::new()
            .padding(12.0)
            .gap(6.0)
            .child(TextInput::new().autofocus())
            .child(Button::new("OK").role(ButtonRole::Default))
            .into()
    })));
    let input = driver.focused().expect("the input has focus");
    let ok = find_text(&driver, "OK");
    driver.clear_events();
    press(
        &mut driver,
        Key::Character('u'),
        Modifiers::CONTROL | Modifiers::SHIFT,
    );
    for c in "0061".chars() {
        press(&mut driver, Key::Character(c), Modifiers::NONE);
    }
    press(&mut driver, Key::Enter, Modifiers::NONE);
    assert_eq!(text_of(&driver, input), "a", "{:?}", driver.events());
    let submitted = |driver: &GtkTestDriver| {
        driver
            .events()
            .iter()
            .filter(|e| matches!(e, Event::Submitted { .. }))
            .count()
    };
    assert_eq!(submitted(&driver), 0, "{:?}", driver.events());
    assert!(clicks(&driver).is_empty(), "{:?}", driver.events());

    driver.clear_events();
    press(&mut driver, Key::Enter, Modifiers::NONE);
    assert_eq!(submitted(&driver), 1, "{:?}", driver.events());
    assert_eq!(clicks(&driver), [ok]);
}

/// Assistive technology can click a clickable surface: AT-SPI offers an
/// action on it, and `DoAction(0)` reports `Clicked`. A surface that is not
/// clickable offers none.
fn a_clickable_surface_offers_a_press_action() {
    if !harness::accessibility_bus_available() {
        return;
    }
    let mut driver = boot(App::new().window(Window::new("Actions", || {
        Row::new()
            .padding(12.0)
            .gap(6.0)
            .child(
                Surface::new()
                    .a11y_label("Clickable")
                    .on_click(|| {})
                    .width(50.0)
                    .height(50.0),
            )
            .child(Surface::new().a11y_label("Inert").width(50.0).height(50.0))
            .into()
    })));
    let surfaces: Vec<WidgetId> = driver
        .widgets()
        .into_iter()
        .filter(|(_, k)| *k == WidgetKind::Surface)
        .map(|(id, _)| id)
        .collect();
    let (clickable, inert) = (surfaces[0], surfaces[1]);
    let actions = driver.a11y_actions(clickable).expect("AT-SPI actions");
    assert!(
        !actions.is_empty(),
        "no AT-SPI action on a clickable surface"
    );
    let inert_actions = driver.a11y_actions(inert).expect("AT-SPI actions");
    assert!(
        inert_actions.is_empty(),
        "an inert surface offers {inert_actions:?}"
    );
    driver.clear_events();
    assert_eq!(driver.a11y_do_action(clickable, 0), Ok(true));
    driver.pump(SETTLE);
    assert_eq!(clicks(&driver), [clickable]);
}

/// `AccessibilityHidden` is reactive both ways: a widget created hidden
/// from assistive technology is added to its tree when the flag clears,
/// and removed when it is set again: in the AT-SPI tree, and in what GTK
/// announces to a screen reader.
fn an_a11y_hidden_widget_can_be_revealed_and_hidden_again() {
    if !harness::accessibility_bus_available() {
        return;
    }
    let mut driver = boot(App::new().window(Window::new("Hidden", || {
        let hidden = signal(true);
        Column::new()
            .padding(12.0)
            .gap(6.0)
            .child(Button::new("Toggle").on_click(move || hidden.update(|h| *h = !*h)))
            .child(Text::new("Details").a11y_hidden(move || hidden.get()))
            .into()
    })));
    let toggle = find_text(&driver, "Toggle");
    let tree = |driver: &GtkTestDriver| driver.a11y_tree().expect("AT-SPI tree");
    assert!(!tree(&driver).contains("Details"), "{}", tree(&driver));
    driver.a11y_record_tree_changes().expect("AT-SPI events");
    driver.perform(toggle, NativeAction::Click);
    driver.pump(SETTLE);
    assert!(
        tree(&driver).contains("text \"Details\""),
        "{}",
        tree(&driver)
    );
    // Shown now, so its node can be looked up.
    let path = driver
        .a11y_node_path(find_text(&driver, "Details"))
        .expect("AT-SPI node");
    let changes = |driver: &GtkTestDriver| -> Vec<String> {
        driver
            .a11y_tree_changes()
            .into_iter()
            .filter(|(_, child)| *child == path)
            .map(|(detail, _)| detail)
            .collect()
    };
    assert_eq!(
        changes(&driver),
        ["add"],
        "{:?}",
        driver.a11y_tree_changes()
    );

    driver.perform(toggle, NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(changes(&driver), ["add", "remove"]);
    assert!(!tree(&driver).contains("Details"), "{}", tree(&driver));

    driver.perform(toggle, NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(changes(&driver), ["add", "remove", "add"]);
}

/// `Capabilities::announcements`: `announce` reaches assistive technology
/// as an AT-SPI announcement with its message (`gtk_accessible_announce`),
/// and `AccessibilityRole::Status` is GTK's status role.
fn an_announcement_is_read_out_and_status_is_gtks_status_role() {
    let mut driver = boot(App::new().window(Window::new("Announce", || {
        Column::new()
            .padding(12.0)
            .gap(6.0)
            .child(Button::new("Save").on_click(|| {
                assert!(announce("Saved 3 files"), "announcements are supported");
                assert!(announce_with("Offline", AnnouncementPriority::Assertive));
            }))
            .child(
                Surface::new()
                    .a11y_role(AccessibilityRole::Status)
                    .a11y_label("Ready")
                    .test_id("status")
                    .child(Text::new("Ready")),
            )
            .into()
    })));
    let status = driver
        .widgets()
        .into_iter()
        .find(|(_, kind)| *kind == WidgetKind::Surface)
        .expect("the status surface")
        .0;
    assert_eq!(
        driver.native_widget(status).unwrap().accessible_role(),
        gtk4::AccessibleRole::Status
    );
    if !harness::accessibility_bus_available() {
        return;
    }
    driver.a11y_record_tree_changes().expect("AT-SPI events");
    driver.perform(find_text(&driver, "Save"), NativeAction::Click);
    driver.pump(SETTLE);
    let changes = driver.a11y_tree_changes();
    for (what, text) in [
        ("announcement", "Saved 3 files"),
        ("assertive announcement", "Offline"),
    ] {
        assert!(
            changes.iter().any(|(d, m)| d == what && m == text),
            "{what}: {changes:?}"
        );
    }
}

/// Reading the tree runs the main loop (GTK answers AT-SPI from it), so a
/// timer fires mid-walk and updates the UI: the walk must not hold the
/// backend's state while it waits.
fn the_a11y_tree_reads_while_a_fast_timer_runs() {
    if !harness::accessibility_bus_available() {
        return;
    }
    let ticks = Rc::new(Cell::new(0u64));
    let seen = ticks.clone();
    let driver = boot(App::new().window(Window::new("Timer", move || {
        let count = signal(0u64);
        let seen = seen.clone();
        interval(4, move || {
            count.update(|t| *t += 1);
            seen.set(seen.get() + 1);
        })
        .detach();
        let mut column = Column::new().child(Text::dynamic(move || count.get().to_string()));
        for i in 0..20 {
            column = column.child(Button::new(format!("Item {i}")));
        }
        column.into()
    })));
    let before = ticks.get();
    for _ in 0..3 {
        let tree = driver.a11y_tree().expect("AT-SPI tree");
        assert!(tree.contains("Item 19"), "{tree}");
    }
    assert!(
        ticks.get() > before,
        "the timer did not run during the reads"
    );
}

/// The reported focus is the active window's. Activating the other window
/// (a real X focus change) reports the loss in the old window, then the
/// gain of the new window's focus widget, and back again.
fn switching_windows_moves_the_reported_focus() {
    let window = |title: &'static str, placeholder: &'static str| {
        Window::new(title, move || {
            Column::new()
                .padding(12.0)
                .child(TextInput::new().placeholder(placeholder))
                .into()
        })
        .size(240.0, 120.0)
    };
    let mut driver = boot(
        App::new()
            .window(window("First", "one"))
            .window(window("Second", "two")),
    );
    let inputs: Vec<WidgetId> = driver
        .widgets()
        .into_iter()
        .filter(|(_, k)| *k == WidgetKind::TextInput)
        .map(|(id, _)| id)
        .collect();
    let (one, two) = (inputs[0], inputs[1]);
    let first = driver.window(MAIN).unwrap();
    let second = driver.window(WindowId(2)).unwrap();
    // Switch windows as a window manager does (an X focus change), and
    // wait until GTK sees the window active.
    let activate = |driver: &mut GtkTestDriver, window: &gtk4::ApplicationWindow| {
        let id = if window.title().as_deref() == Some("First") {
            MAIN
        } else {
            WindowId(2)
        };
        driver.activate_window(id);
        for _ in 0..40 {
            driver.pump(Duration::from_millis(50));
            if window.is_active() {
                break;
            }
        }
        assert!(
            window.is_active(),
            "{:?} never became active",
            window.title()
        );
        driver.pump(SETTLE);
    };
    activate(&mut driver, &second);
    driver.perform(two, NativeAction::Focus);
    driver.pump(SETTLE);
    activate(&mut driver, &first);
    driver.perform(one, NativeAction::Focus);
    driver.pump(SETTLE);
    assert_eq!(driver.focused(), Some(one));

    driver.clear_events();
    activate(&mut driver, &second);
    assert_eq!(focus_reports(&driver), [(one, false), (two, true)]);

    driver.clear_events();
    activate(&mut driver, &first);
    assert_eq!(focus_reports(&driver), [(two, false), (one, true)]);
}

/// Type a value into the focused number input with real keys: select all,
/// then the digits.
fn type_number(driver: &mut GtkTestDriver, digits: &str) {
    press(driver, Key::Character('a'), Modifiers::CONTROL);
    for c in digits.chars() {
        press(driver, Key::Character(c), Modifiers::NONE);
    }
}

fn values(driver: &GtkTestDriver, id: WidgetId) -> Vec<f64> {
    driver
        .events()
        .into_iter()
        .filter_map(|e| match e {
            Event::ValueChanged { id: w, value } if w == id => Some(value),
            _ => None,
        })
        .collect()
}

/// Return in a number input commits what is typed, exactly, even though
/// dispatch consumes Return (GTK's spin button never sees it).
fn return_commits_a_typed_number_without_a_default_button() {
    let mut driver = boot(App::new().window(Window::new("Number", || {
        Column::new()
            .padding(12.0)
            .child(NumberInput::new(0.0, 100.0).step(5.0).autofocus())
            .into()
    })));
    let id = only(&driver, WidgetKind::NumberInput);
    assert_eq!(driver.focused(), Some(id));
    driver.clear_events();
    type_number(&mut driver, "37");
    assert!(
        values(&driver, id).is_empty(),
        "typing alone commits nothing"
    );
    press(&mut driver, Key::Enter, Modifiers::NONE);
    assert_eq!(values(&driver, id), [37.0], "{:?}", driver.events());
    assert_eq!(driver.snapshot(id).unwrap().value, Some(37.0));
}

/// With a default button, Return commits the number first: the button's
/// handler sees the typed value.
fn return_commits_a_typed_number_before_the_default_button() {
    let seen = Rc::new(Cell::new(f64::NAN));
    let record = seen.clone();
    let mut driver = boot(App::new().window(Window::new("Number", move || {
        let value = signal(0.0f64);
        let record = record.clone();
        Column::new()
            .padding(12.0)
            .gap(6.0)
            .child(
                NumberInput::new(0.0, 100.0)
                    .value(move || value.get())
                    .on_change(move |v| value.set(v))
                    .autofocus(),
            )
            .child(
                Button::new("Apply")
                    .role(ButtonRole::Default)
                    .on_click(move || record.set(value.get())),
            )
            .into()
    })));
    let id = only(&driver, WidgetKind::NumberInput);
    let apply = find_text(&driver, "Apply");
    driver.clear_events();
    type_number(&mut driver, "42.5");
    press(&mut driver, Key::Enter, Modifiers::NONE);
    assert_eq!(values(&driver, id), [42.5], "{:?}", driver.events());
    assert_eq!(clicks(&driver), [apply]);
    assert_eq!(seen.get(), 42.5, "the default button ran before the commit");
}

/// Buttons and drop-downs sized by their text alone (no stretch, no
/// shrink), with text narrower than any theme minimum, still get at least
/// GTK's minimum width.
fn intrinsic_widths_are_at_least_the_gtk_minimum() {
    let driver = boot(
        App::new().window(
            Window::new("Intrinsic", || {
                Row::new()
                    .padding(12.0)
                    .gap(6.0)
                    .child(Button::new(""))
                    .child(Button::new("x"))
                    .child(Button::new("+").control_size(ControlSize::Small))
                    .child(Button::new("i").control_size(ControlSize::Large))
                    .child(Select::new([""]))
                    .child(Select::new(["x"]).control_size(ControlSize::Small))
                    .into()
            })
            .size(640.0, 160.0),
        ),
    );
    let mut below = Vec::new();
    for (id, kind) in driver.widgets() {
        let (Some(alloc), Some(min)) = (driver.allocation(id), driver.minimum_size(id)) else {
            continue;
        };
        if alloc.width < min.width || alloc.height < min.height {
            below.push(format!(
                "{id} {kind:?} {:?}: {}x{} < {}x{}",
                text_of(&driver, id),
                alloc.width,
                alloc.height,
                min.width,
                min.height
            ));
        }
    }
    assert!(below.is_empty(), "{below:#?}");
}

/// AT-SPI reads a number input's value in the app's units (not the scaled
/// units GTK's adjustment holds for a fine step), and a disabled text area
/// as disabled.
fn a11y_values_and_disabled_text_areas_equal_headless() {
    if !harness::accessibility_bus_available() {
        return;
    }
    fn app() -> App {
        App::new().window(Window::new("State", || {
            Column::new()
                .padding(12.0)
                .gap(6.0)
                .child(TextArea::new().enabled(false))
                .child(NumberInput::new(0.0, 1.0).step(0.000_001).value(|| 0.25))
                .into()
        }))
    }
    let mut driver = GtkTestDriver::with_measurer(app(), HeuristicMeasurer).expect("GTK driver");
    driver.pump(SETTLE);
    let ours = driver.a11y_tree().expect("AT-SPI tree");
    let headless = HeadlessUi::new(app()).a11y_tree();
    assert_eq!(ours, headless);
    assert!(ours.contains("value=0.25"), "{ours}");
    assert!(ours.contains("text-area value=\"\" disabled"), "{ours}");

    // A step changes the value; AT-SPI follows in the app's units.
    let id = only(&driver, WidgetKind::NumberInput);
    driver.perform(id, NativeAction::Step(true));
    driver.pump(SETTLE);
    let ours = driver.a11y_tree().expect("AT-SPI tree");
    assert!(ours.contains("value=0.250001"), "{ours}");
}

/// What a control shows: its kind, text, value and checked state.
type Shown = (WidgetKind, Option<String>, Option<f64>, Option<bool>);

/// A disabled control takes no write from assistive technology: no text
/// (`EditableText.SetTextContents`), no value (`Value.CurrentValue`) and
/// no action (`Action.DoAction`), whether it is disabled itself or through
/// a surface around it, and after that surface was disabled, enabled and
/// disabled again while mounted. Nothing reaches the app, and the controls
/// keep what they showed.
fn a_disabled_control_refuses_every_accessibility_write() {
    use aluminium_core::protocol::{Mutation, Prop};
    if !harness::accessibility_bus_available() {
        return;
    }
    thread_local! {
        static WRITES: Cell<u32> = const { Cell::new(0) };
    }
    let written = || WRITES.with(|w| w.take());
    // `direct`: each control is disabled itself; otherwise its surface is,
    // a plain one or a clickable one (focusable as every clickable one is,
    // and no calendar's day: it keeps nothing while disabled).
    for (direct, clickable) in [(true, false), (false, false), (false, true)] {
        written();
        let app = App::new().window(
            Window::new("Disabled", move || {
                let write = || WRITES.with(|w| w.set(w.get() + 1));
                let (themed, plain, area) = (
                    signal(String::new()),
                    signal(String::new()),
                    signal(String::new()),
                );
                let (level, amount) = (signal(0.0f64), signal(0.0f64));
                let on = !direct;
                let controls = Column::new()
                    .gap(6.0)
                    .child(ThemeScope::control_style(
                        ControlStyle::Themed,
                        TextInput::new()
                            .bind(themed)
                            .enabled(on)
                            .on_input(move |_| write()),
                    ))
                    .child(
                        TextInput::new()
                            .bind(plain)
                            .enabled(on)
                            .on_input(move |_| write()),
                    )
                    .child(
                        TextArea::new()
                            .bind(area)
                            .enabled(on)
                            .on_input(move |_| write()),
                    )
                    .child(
                        Slider::new(0.0, 10.0)
                            .bind(level)
                            .enabled(on)
                            .on_change(move |_| write()),
                    )
                    .child(
                        NumberInput::new(0.0, 10.0)
                            .bind(amount)
                            .enabled(on)
                            .on_change(move |_| write()),
                    )
                    .child(
                        Checkbox::new("Check")
                            .enabled(on)
                            .on_toggle(move |_| write()),
                    )
                    .child(Switch::new().enabled(on).on_toggle(move |_| write()))
                    .child(Button::new("Press").enabled(on).on_click(write));
                Column::new()
                    .padding(12.0)
                    .child(match clickable {
                        true => Surface::new().padding(6.0).on_click(|| {}).child(controls),
                        false => Surface::new().padding(6.0).child(controls),
                    })
                    .into()
            })
            .size(360.0, 480.0),
        );
        let mut driver = boot(app);
        if !direct {
            // The surface around them all (a themed field has its own).
            let surface = driver
                .widgets()
                .into_iter()
                .filter(|(_, kind)| *kind == WidgetKind::Surface)
                .max_by_key(|(id, _)| {
                    let frame = driver.snapshot(*id).expect("a snapshot").frame;
                    (frame.width * frame.height) as u64
                })
                .map(|(id, _)| id)
                .expect("a surface");
            for enabled in [false, true, false] {
                driver.apply_mutations(vec![Mutation::SetProp {
                    id: surface,
                    prop: Prop::Enabled(enabled),
                }]);
                driver.pump(SETTLE);
            }
        }
        let what = match (direct, clickable) {
            (true, _) => "disabled itself",
            (false, false) => "in a disabled surface",
            (false, true) => "in a disabled clickable surface",
        };
        let shown = |driver: &GtkTestDriver| {
            let mut shown: Vec<Shown> = driver
                .widgets()
                .into_iter()
                .filter(|(_, kind)| *kind != WidgetKind::Surface)
                .map(|(id, kind)| {
                    let s = driver.snapshot(id).expect("a snapshot");
                    (kind, s.text, s.value, s.checked)
                })
                .collect();
            shown.sort_by_key(|(kind, ..)| format!("{kind:?}"));
            shown
        };
        let before = shown(&driver);
        driver.clear_events();
        let tree = driver.a11y_tree().expect("AT-SPI tree");
        for (id, kind) in driver.widgets() {
            match kind {
                WidgetKind::TextInput | WidgetKind::TextArea | WidgetKind::NumberInput => {
                    let _ = driver.a11y_set_text(id, "dictated");
                }
                _ => {}
            }
            if matches!(kind, WidgetKind::Slider | WidgetKind::NumberInput) {
                let _ = driver.a11y_set_value(id, 7.0);
            }
            for index in 0..2 {
                let _ = driver.a11y_do_action(id, index);
            }
        }
        driver.pump(SETTLE);
        assert_eq!(shown(&driver), before, "{what}:\n{tree}");
        assert_eq!(written(), 0, "{what}: the app heard a write\n{tree}");
        let events: Vec<Event> = driver
            .events()
            .into_iter()
            .filter(|e| {
                matches!(
                    e,
                    Event::TextChanged { .. }
                        | Event::ValueChanged { .. }
                        | Event::Toggled { .. }
                        | Event::Clicked { .. }
                        | Event::Submitted { .. }
                )
            })
            .collect();
        assert!(events.is_empty(), "{what}: {events:?}");
    }
}

/// The canvas, rendered as GTK draws it, and its device scale: the
/// alpha of each device pixel (the canvas paints no background).
struct Rendered {
    alpha: Vec<u8>,
    width: usize,
    height: usize,
    scale: f32,
}

impl Rendered {
    fn of(canvas: &gtk4::Widget) -> Self {
        let (w, h) = (canvas.width(), canvas.height());
        let paintable = gtk4::WidgetPaintable::new(Some(canvas));
        let snapshot = gtk4::Snapshot::new();
        paintable.snapshot(&snapshot, f64::from(w), f64::from(h));
        let node = snapshot.to_node().expect("the canvas draws");
        let renderer = canvas.native().unwrap().renderer().expect("a renderer");
        let texture = renderer.render_texture(
            &node,
            Some(&gtk4::graphene::Rect::new(0.0, 0.0, w as f32, h as f32)),
        );
        let (width, height) = (texture.width() as usize, texture.height() as usize);
        let stride = width * 4;
        let mut pixels = vec![0u8; stride * height];
        texture.download(&mut pixels, stride);
        // Memory format B8G8R8A8 premultiplied: alpha is byte 3.
        let alpha = pixels.chunks(4).map(|p| p[3]).collect();
        Rendered {
            alpha,
            width,
            height,
            scale: height as f32 / h as f32,
        }
    }

    /// Whether anything is drawn in the logical rectangle (clamped).
    fn inked(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> bool {
        let px = |v: f32, max: usize| ((v * self.scale).round().max(0.0) as usize).min(max);
        let (x0, x1) = (px(x0, self.width), px(x1, self.width));
        let (y0, y1) = (px(y0, self.height), px(y1, self.height));
        (y0..y1).any(|y| (x0..x1).any(|x| self.alpha[y * self.width + x] > 0))
    }

    /// Whether anything is drawn outside every one of `frames`.
    fn inked_outside(&self, frames: &[aluminium_core::Rect]) -> Option<(usize, usize)> {
        for y in 0..self.height {
            for x in 0..self.width {
                if self.alpha[y * self.width + x] == 0 {
                    continue;
                }
                let (lx, ly) = ((x as f32 + 0.5) / self.scale, (y as f32 + 0.5) / self.scale);
                let inside = frames
                    .iter()
                    .any(|f| lx >= f.x && ly >= f.y && lx < f.x + f.width && ly < f.y + f.height);
                if !inside {
                    return Some((x, y));
                }
            }
        }
        None
    }
}

/// A wrapping label with a line limit and no truncation (omitted means
/// `Truncation::None`) is not ellipsized, and draws its first lines and
/// nothing below its last allowed line: at its natural height (the core
/// sizes it for two lines) and in a frame far taller than that. Nothing
/// is drawn outside either frame. Read from what GTK renders.
fn a_line_limit_without_truncation_clips_after_its_last_line() {
    let long = "First row Second row Third row Fourth row Fifth row Sixth row \
                Seventh row Eighth row";
    let driver = boot(
        App::new().window(
            Window::new("Labels", move || {
                Column::new()
                    .padding(10.0)
                    .gap(12.0)
                    .align(Align::Start)
                    .child(Text::new(long).wrap().width(70.0).line_limit(2))
                    .child(
                        Text::new(long)
                            .wrap()
                            .width(70.0)
                            .height(200.0)
                            .line_limit(2),
                    )
                    .into()
            })
            .size(200.0, 320.0),
        ),
    );
    let ids: Vec<WidgetId> = driver
        .widgets()
        .into_iter()
        .filter(|(_, k)| *k == WidgetKind::Label)
        .map(|(id, _)| id)
        .collect();
    assert_eq!(ids.len(), 2);
    let canvas = driver.native_widget(ids[0]).unwrap().parent().unwrap();
    let rendered = Rendered::of(&canvas);
    let mut frames = Vec::new();
    for (id, what) in ids.iter().zip(["natural", "oversized"]) {
        assert_eq!(driver.truncation(*id), Some(Truncation::None), "{what}");
        let label: gtk4::Label = driver.native_widget(*id).unwrap().downcast().unwrap();
        assert_eq!(
            label.ellipsize(),
            gtk4::pango::EllipsizeMode::None,
            "{what}"
        );
        let layout = label.layout();
        let lines = layout.line_count();
        assert!(
            lines > 2,
            "{what}: the text needs more than two lines ({lines})"
        );
        let line = layout.pixel_size().1 as f32 / lines as f32;
        let frame = driver.frame(*id).unwrap();
        frames.push(frame);
        let (_, offset) = label.layout_offsets();
        let top = frame.y + offset as f32;
        let (x0, x1) = (frame.x, frame.x + frame.width);
        // Each of the first two lines draws (a band in the middle of the
        // line, clear of its neighbours' ascenders and descenders).
        for n in 0..2 {
            let mid = top + (n as f32 + 0.5) * line;
            assert!(
                rendered.inked(x0, mid - line / 4.0, x1, mid + line / 4.0),
                "{what}: line {} is not drawn (frame {frame:?}, layout top {top})",
                n + 1
            );
        }
        // Nothing below the second line, inside the frame.
        assert!(
            !rendered.inked(x0, top + 2.0 * line + 1.0, x1, frame.y + frame.height),
            "{what}: drawn below the second line (frame {frame:?}, line {line})"
        );
    }
    assert_eq!(
        rendered.inked_outside(&frames),
        None,
        "drawn outside the frames"
    );
}

/// The window's default widget is the first `Default` button in document
/// order, also after a keyed reorder swaps two of them.
fn a_reorder_moves_the_window_default_widget() {
    let mut driver = boot(App::new().window(Window::new("Defaults", || {
        let items = signal(vec!["A", "B"]);
        Column::new()
            .padding(12.0)
            .gap(6.0)
            .child(Button::new("Reverse").on_click(move || items.update(|v| v.reverse())))
            .child(list_keyed(
                move || items.get(),
                |item| *item,
                |_, item| Button::new(*item).role(ButtonRole::Default).into(),
            ))
            .into()
    })));
    let a = driver.native_widget(find_text(&driver, "A"));
    let b = driver.native_widget(find_text(&driver, "B"));
    let window = driver.window(MAIN).unwrap();
    assert_eq!(window.default_widget(), a);
    driver.perform(find_text(&driver, "Reverse"), NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(window.default_widget(), b);
    // Return clicks it too.
    let b_id = find_text(&driver, "B");
    driver.clear_events();
    press(&mut driver, Key::Enter, Modifiers::NONE);
    assert_eq!(clicks(&driver), [b_id]);
}

/// While the driver holds timers (the test kit does for a capture), an
/// indeterminate bar's marquee stands still, wherever a slow machine got
/// to; let go, it moves again.
fn holding_timers_holds_the_marquee() {
    let mut driver = GtkTestDriver::with_measurer(
        App::new().window(
            Window::new("Busy", || {
                Column::new()
                    .padding(12.0)
                    .child(ProgressBar::new().indeterminate(|| true).width(200.0))
                    .into()
            })
            .size(240.0, 60.0),
        ),
        HeuristicMeasurer,
    )
    .expect("GTK driver");
    driver.hold_timers(true);
    driver.pump(SETTLE);
    let pixels = |driver: &GtkTestDriver| {
        let c = driver.capture(MAIN).expect("a capture");
        (0..c.width)
            .map(|x| c.pixel(x, c.height / 2).map(|p| (p.r, p.g, p.b, p.a)))
            .chain((0..c.height).map(|y| c.pixel(c.width / 2, y).map(|p| (p.r, p.g, p.b, p.a))))
            .collect::<Vec<_>>()
    };
    let run = |driver: &mut GtkTestDriver, ms: u64| {
        let until = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < until {
            driver.pump(Duration::from_millis(50));
        }
    };
    let held = pixels(&driver);
    run(&mut driver, 450);
    assert!(held == pixels(&driver), "held, the marquee stands still");
    driver.hold_timers(false);
    // GTK paces the marquee by the gap between the last two pulses, so it
    // sets off slowly after the pause.
    let moved = (0..20).any(|_| {
        run(&mut driver, 150);
        held != pixels(&driver)
    });
    assert!(moved, "let go, it moves");
}

/// A marquee that has been moving a while stops when the timers are held
/// (a capture scene lets them run during a wait, then holds them again).
fn holding_timers_stops_a_marquee_already_moving() {
    for animations in [false, true] {
        if let Some(settings) = gtk4::Settings::default() {
            settings.set_gtk_enable_animations(animations);
        }
        let mut driver = GtkTestDriver::with_measurer(
            App::new().window(
                Window::new("Busy", || {
                    Column::new()
                        .padding(12.0)
                        .child(ProgressBar::new().indeterminate(|| true).width(200.0))
                        .into()
                })
                .size(240.0, 60.0),
            ),
            HeuristicMeasurer,
        )
        .expect("GTK driver");
        let run = |driver: &mut GtkTestDriver, ms: u64| {
            let until = Instant::now() + Duration::from_millis(ms);
            while Instant::now() < until {
                driver.pump(Duration::from_millis(10));
            }
        };
        let pixels = |driver: &GtkTestDriver| driver.capture(MAIN).expect("a capture").pixels;
        run(&mut driver, 650);
        let moving = pixels(&driver);
        run(&mut driver, 150);
        assert!(
            moving != pixels(&driver),
            "it was moving (animations {animations})"
        );
        driver.hold_timers(true);
        run(&mut driver, 50);
        let held = pixels(&driver);
        run(&mut driver, 450);
        assert!(
            held == pixels(&driver),
            "held, the moving marquee stopped (animations {animations})"
        );
    }
    if let Some(settings) = gtk4::Settings::default() {
        settings.set_gtk_enable_animations(true);
    }
}

/// GTK shows an overlay scroll bar when its content changes and fades it out
/// a second later, so a picture depends on when it is taken: with the timers
/// held the bar is hidden, and let go it is back.
fn holding_timers_hides_overlay_scroll_bars() {
    let mut driver = boot(
        App::new().window(
            Window::new("Long", || {
                Scroll::new(
                    Surface::new()
                        .background(Rgba::rgb(250, 250, 250))
                        .min_height(2000.0),
                )
                .grow()
                .into()
            })
            .size(240.0, 200.0),
        ),
    );
    // Where the bar is, clear of the shade at the edge it scrolled from.
    let strip = |driver: &GtkTestDriver| {
        let c = driver.capture(MAIN).expect("a capture");
        (c.width - 12..c.width)
            .flat_map(|x| (12..c.height - 12).map(move |y| (x, y)))
            .map(|(x, y)| c.pixel(x, y).map(|p| (p.r, p.g, p.b, p.a)))
            .collect::<Vec<_>>()
    };
    let blank = |strip: &[Option<(u8, u8, u8, u8)>]| strip.iter().all(|p| *p == strip[0]);
    // Scroll, there and back, so that the bar is due to show; whether it does.
    let mut up = true;
    let mut shows = |driver: &mut GtkTestDriver| {
        up = !up;
        driver.wheel(MAIN, (100.0, 100.0), up, 1).expect("a wheel");
        driver.pump(Duration::from_millis(20));
        !blank(&strip(driver))
    };
    // On a busy machine the bar may have faded by the time it is looked at.
    let limit = Duration::from_secs(30);
    let until = Instant::now() + limit;
    while !shows(&mut driver) {
        assert!(Instant::now() < until, "the bar shows after a scroll");
    }
    driver.hold_timers(true);
    let until = Instant::now() + limit;
    while shows(&mut driver) {
        assert!(Instant::now() < until, "held, it is hidden");
    }
    // Hidden, not only faded: each of these would show it.
    for _ in 0..10 {
        assert!(!shows(&mut driver), "held, a scroll does not show it");
    }
    driver.hold_timers(false);
    let until = Instant::now() + limit;
    while !shows(&mut driver) {
        assert!(Instant::now() < until, "let go, it shows again");
    }
}

/// `indeterminate` reads the progress bar (pulsing or not), following the
/// prop both ways; `window_scale` is what the core was told.
fn indeterminate_and_window_scale_read_back() {
    let mut driver = boot(App::new().window(Window::new("Progress", || {
        let busy = signal(true);
        Column::new()
            .padding(12.0)
            .gap(6.0)
            .child(Button::new("Flip").on_click(move || busy.update(|b| *b = !*b)))
            .child(
                ProgressBar::new()
                    .value(|| 0.5)
                    .indeterminate(move || busy.get()),
            )
            .child(Text::new("not a bar"))
            .into()
    })));
    let bar = only(&driver, WidgetKind::ProgressBar);
    assert_eq!(driver.indeterminate(bar), Some(true));
    assert_eq!(driver.indeterminate(find_text(&driver, "not a bar")), None);
    driver.perform(find_text(&driver, "Flip"), NativeAction::Click);
    driver.pump(SETTLE);
    assert_eq!(driver.indeterminate(bar), Some(false));

    assert_eq!(driver.window_scale(MAIN), driver.scale(MAIN).unwrap());
    driver.simulate_scale(MAIN, 1.5);
    driver.pump(SETTLE);
    assert_eq!(driver.window_scale(MAIN), 1.5);
}

/// Two windows with the same title: AT-SPI lookups find each widget in its
/// own window (distinct nodes; an action presses the right one), and the
/// tree lists both windows' content.
fn accessibility_finds_windows_by_identity_not_title() {
    if !harness::accessibility_bus_available() {
        return;
    }
    let window = |caption: &'static str| {
        Window::new("Same", move || {
            Column::new()
                .padding(12.0)
                .child(
                    Surface::new()
                        .a11y_label(caption)
                        .on_click(|| {})
                        .width(50.0)
                        .height(50.0),
                )
                .into()
        })
        .size(120.0, 100.0)
    };
    let mut driver = boot(App::new().window(window("One")).window(window("Two")));
    let surfaces: Vec<WidgetId> = driver
        .widgets()
        .into_iter()
        .filter(|(_, k)| *k == WidgetKind::Surface)
        .map(|(id, _)| id)
        .collect();
    assert_eq!(surfaces.len(), 2);
    let paths: Vec<String> = surfaces
        .iter()
        .map(|id| driver.a11y_node_path(*id).expect("AT-SPI node"))
        .collect();
    assert_ne!(paths[0], paths[1]);
    for id in &surfaces {
        driver.clear_events();
        assert_eq!(driver.a11y_do_action(*id, 0), Ok(true));
        driver.pump(SETTLE);
        assert_eq!(clicks(&driver), [*id]);
    }
    let tree = driver.a11y_tree().expect("AT-SPI tree");
    let one = tree.find("\"One\"").expect("window one's content");
    let two = tree.find("\"Two\"").expect("window two's content");
    assert!(one < two, "{tree}");
    assert_eq!(tree.matches("window \"Same\"").count(), 2, "{tree}");
}

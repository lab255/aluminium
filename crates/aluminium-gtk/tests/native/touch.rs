//! Fingers: what a tap, a pan and a long press do on the widgets the backend
//! takes presses for itself (surfaces, the core's composed lists, cell grids)
//! and on a native table's rows. The virtual X server has no touch screen:
//! `GtkTestDriver::touch` gives GDK a touch screen's events, which GTK then
//! picks widgets for and runs through its gestures.

use crate::harness::Case;
use aluminium_core::components::content::{Activation, BuildRows, List, ListRow};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    Event, Mutation, PointerEvent, PointerMask, PointerPhase, Prop, WidgetKind,
};
use aluminium_core::view::{show_modal_overlay, Dyn, OverlayHandle, OverlayPlacement};
use aluminium_core::{AccessibilityRole, WidgetId, WindowId};
use aluminium_gtk::{GtkTestDriver, TouchStep};
use gtk4::prelude::*;
use std::cell::RefCell;
use std::time::Duration;

pub const CASES: &[Case] = &[
    ("touch_two_fingers_on_one_widget", two_fingers_on_one_widget),
    (
        "touch_a_finger_and_the_mouse_on_one_widget",
        a_finger_and_the_mouse_on_one_widget,
    ),
    (
        "touch_a_finger_and_the_mouse_on_one_grid",
        a_finger_and_the_mouse_on_one_grid,
    ),
    (
        "touch_a_row_is_held_by_the_input_that_took_it",
        a_row_is_held_by_the_input_that_took_it,
    ),
    (
        "touch_a_press_that_is_taken_away_ends_once",
        a_press_that_is_taken_away_ends_once,
    ),
    (
        "touch_what_goes_while_a_finger_waits_gets_nothing",
        what_goes_while_a_finger_waits_gets_nothing,
    ),
    (
        "touch_a_grid_with_nothing_to_scroll_selects",
        a_grid_with_nothing_to_scroll_selects,
    ),
    (
        "touch_a_grid_with_nothing_to_scroll_is_in_a_scroller",
        a_grid_with_nothing_to_scroll_is_in_a_scroller,
    ),
    (
        "touch_a_finger_that_moves_is_not_held",
        a_finger_that_moves_is_not_held,
    ),
    (
        "touch_a_tap_selects_a_row_and_a_second_activates_it",
        a_tap_selects_a_row_and_a_second_activates_it,
    ),
    (
        "touch_a_pan_scrolls_a_list_and_selects_nothing",
        a_pan_scrolls_a_list_and_selects_nothing,
    ),
    (
        "touch_a_long_press_opens_a_rows_menu",
        a_long_press_opens_a_rows_menu,
    ),
    (
        "touch_a_tap_is_one_press_for_what_is_topmost",
        a_tap_is_one_press_for_what_is_topmost,
    ),
    (
        "touch_a_drag_across_a_scrolling_view_is_the_widgets",
        a_drag_across_a_scrolling_view_is_the_widgets,
    ),
    ("touch_a_held_finger_presses", a_held_finger_presses),
    (
        "touch_taps_and_pans_on_a_cell_grid",
        taps_and_pans_on_a_cell_grid,
    ),
    (
        "touch_nothing_disabled_or_covered_takes_a_tap",
        nothing_disabled_or_covered_takes_a_tap,
    ),
    (
        "touch_a_widget_gone_under_the_finger_leaves_the_next_tap",
        a_widget_gone_under_the_finger_leaves_the_next_tap,
    ),
    (
        "touch_a_slider_in_a_table_holds_its_row",
        a_slider_in_a_table_holds_its_row,
    ),
    (
        "touch_a_tap_in_a_list_is_not_the_surfaces_under_it",
        a_tap_in_a_list_is_not_the_surfaces_under_it,
    ),
    (
        "touch_a_long_press_with_no_menu_is_a_tap",
        a_long_press_with_no_menu_is_a_tap,
    ),
    ("touch_a_dialog_ends_each_finger", a_dialog_ends_each_finger),
    (
        "touch_a_dialog_that_comes_and_goes_ends_a_tap",
        a_dialog_that_comes_and_goes_ends_a_tap,
    ),
    (
        "touch_a_tap_in_an_open_list_is_not_the_windows",
        a_tap_in_an_open_list_is_not_the_windows,
    ),
    (
        "touch_only_the_first_finger_counts",
        only_the_first_finger_counts,
    ),
    (
        "touch_a_second_finger_leaves_a_long_press",
        a_second_finger_leaves_a_long_press,
    ),
    (
        "touch_one_press_at_a_time_of_every_kind",
        one_press_at_a_time_of_every_kind,
    ),
    (
        "touch_what_takes_no_more_presses_gets_none",
        what_takes_no_more_presses_gets_none,
    ),
    (
        "touch_a_press_whose_widget_goes_is_over",
        a_press_whose_widget_goes_is_over,
    ),
    (
        "touch_a_tap_on_a_surface_in_a_tables_row_is_its",
        a_tap_on_a_surface_in_a_tables_row_is_its,
    ),
];

const W: WindowId = WindowId(1);
const SETTLE: Duration = Duration::from_millis(300);
/// Longer than GTK's long press.
const LONG: Duration = Duration::from_millis(800);

thread_local! {
    static SHOWN: RefCell<Option<OverlayHandle>> = const { RefCell::new(None) };
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn log(entry: impl Into<String>) {
    LOG.with_borrow_mut(|l| l.push(entry.into()));
}

/// What was logged since the last call.
fn logged() -> Vec<String> {
    LOG.take()
}

fn boot(content: impl Fn() -> View + 'static) -> GtkTestDriver {
    let app = App::new().window(Window::new("Touch", content).size(300.0, 300.0));
    let mut driver = GtkTestDriver::new(app).expect("GTK driver");
    driver.pump(SETTLE);
    logged();
    driver
}

/// Run the loop for all of `time`: `pump` returns once it is idle.
fn wait(driver: &mut GtkTestDriver, time: Duration) {
    let end = std::time::Instant::now() + time;
    while std::time::Instant::now() < end {
        driver.pump(Duration::from_millis(20));
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn touch(driver: &mut GtkTestDriver, step: TouchStep, at: (f32, f32)) {
    driver.touch(W, 1, step, at).expect("a touch");
}

fn tap(driver: &mut GtkTestDriver, at: (f32, f32)) {
    touch(driver, TouchStep::Begin, at);
    touch(driver, TouchStep::End, at);
    driver.pump(SETTLE);
}

/// A finger from `from` to `to` in ten steps, and off.
fn pan(driver: &mut GtkTestDriver, from: (f32, f32), to: (f32, f32)) {
    touch(driver, TouchStep::Begin, from);
    for i in 1..=10 {
        let part = i as f32 / 10.0;
        let at = |a: f32, b: f32| a + (b - a) * part;
        touch(
            driver,
            TouchStep::Move,
            (at(from.0, to.0), at(from.1, to.1)),
        );
        wait(driver, Duration::from_millis(16));
    }
    touch(driver, TouchStep::End, to);
    wait(driver, LONG);
}

fn find(driver: &GtkTestDriver, wanted: impl Fn(&GtkTestDriver, WidgetId) -> bool) -> WidgetId {
    let mut ids = driver.widgets().into_iter().map(|(id, _)| id);
    ids.find(|id| wanted(driver, *id)).expect("the widget")
}

fn text(driver: &GtkTestDriver, text: &str) -> WidgetId {
    find(driver, |d, id| {
        d.snapshot(id).and_then(|s| s.text).as_deref() == Some(text)
    })
}

/// The middle of widget `id` in the window's content.
fn middle(driver: &GtkTestDriver, id: WidgetId) -> (f32, f32) {
    let frame = driver.snapshot(id).expect("a snapshot").frame;
    let widget = driver.native_widget(id).expect("a widget");
    let mut content = widget.clone();
    while let Some(parent) = content.parent().filter(|p| p.type_().name() != "GtkBox") {
        content = parent;
    }
    let (x, y) = (frame.width / 2.0, frame.height / 2.0);
    let at = widget.compute_point(&content, &gtk4::graphene::Point::new(x, y));
    at.map(|p| (p.x(), p.y())).expect("in the window")
}

/// 40 rows, all of them built, whose selection and activation are logged.
fn rows(list: impl Fn(List<u32, u32>) -> List<u32, u32> + 'static) -> GtkTestDriver {
    boot(move || {
        let selected = signal(None::<u32>);
        effect(move || log(format!("selected {:?}", selected.get())));
        let row = |i: &u32| ListRow::new(format!("Row {i}")).disabled(*i == 2);
        list(List::new(|| (0..40).collect(), |i: &u32| *i, row))
            .build_rows(BuildRows::All)
            .selection(selected)
            .on_activate(|rows| log(format!("activated {rows:?}")))
            .into()
    })
}

fn a_tap_selects_a_row_and_a_second_activates_it() {
    let mut d = rows(|list| list);
    let row = middle(&d, text(&d, "Row 1"));
    tap(&mut d, row);
    assert_eq!(logged(), ["selected Some(1)"]);
    wait(&mut d, LONG);
    tap(&mut d, row);
    assert_eq!(logged(), [""; 0], "too late for a second");
    tap(&mut d, row);
    assert_eq!(logged(), ["activated [1]"]);
    let mut d = rows(|list| list.activation(Activation::SingleClick));
    tap(&mut d, row);
    assert_eq!(logged(), ["selected Some(1)", "activated [1]"]);
}

fn a_pan_scrolls_a_list_and_selects_nothing() {
    let mut d = rows(|list| list.activation(Activation::SingleClick));
    let first = text(&d, "Row 0");
    let before = middle(&d, first);
    pan(&mut d, (100.0, 200.0), (100.0, 60.0));
    let after = middle(&d, first);
    assert!(after.1 < before.1 - 80.0, "{before:?} -> {after:?}");
    assert_eq!(logged(), [""; 0]);
    // The next tap is a tap.
    let row = middle(&d, text(&d, "Row 8"));
    tap(&mut d, row);
    assert_eq!(logged(), ["selected Some(8)", "activated [8]"]);
}

fn a_long_press_opens_a_rows_menu() {
    for native in [false, true] {
        let menu = |rows: Vec<u32>| {
            if rows == [0] {
                return Menu::new("Row");
            }
            let open = MenuItem::new("Open", move || log(format!("open {rows:?}")));
            Menu::new("Row").item(open)
        };
        let mut d = rows(move |list| list.activation(Activation::SingleClick).context_menu(menu));
        if native {
            d = boot(move || {
                List::new(
                    || (0..40u32).collect(),
                    |i| *i,
                    |i| ListRow::new(format!("Row {i}")),
                )
                .build_rows(BuildRows::Visible)
                .selection(signal(None))
                .activation(Activation::SingleClick)
                .on_activate(|rows| log(format!("activated {rows:?}")))
                .context_menu(menu)
                .into()
            });
            assert!(d.widgets().iter().any(|(_, k)| *k == WidgetKind::Table));
        }
        let at = (100.0, 60.0);
        // A row that is selected already, which a release would activate.
        tap(&mut d, at);
        assert_eq!(logged().last().map(String::as_str), Some("activated [1]"));
        wait(&mut d, LONG);
        touch(&mut d, TouchStep::Begin, at);
        wait(&mut d, LONG);
        assert!(d.context_menu().is_some(), "native: {native}");
        touch(&mut d, TouchStep::End, at);
        wait(&mut d, SETTLE);
        assert!(d.context_menu().is_some(), "it stays, native: {native}");
        d.choose_context_menu_item(&["Open"]).expect("an item");
        wait(&mut d, SETTLE);
        let heard = logged();
        let opened = heard.contains(&"open [1]".to_string());
        assert!(opened, "native: {native}, {heard:?}");
        let activated = heard.iter().any(|e| e.starts_with("activated"));
        assert!(!activated, "native: {native}, {heard:?}");
        // A tap opens none.
        tap(&mut d, at);
        assert!(d.context_menu().is_none(), "native: {native}");
        assert_eq!(logged().last().map(String::as_str), Some("activated [1]"));
        // One with nothing in it is no tap either.
        let at = (100.0, 20.0);
        tap(&mut d, at);
        assert_eq!(logged().last().map(String::as_str), Some("activated [0]"));
        wait(&mut d, LONG);
        touch(&mut d, TouchStep::Begin, at);
        wait(&mut d, LONG);
        touch(&mut d, TouchStep::End, at);
        wait(&mut d, SETTLE);
        let heard = logged();
        let activated = heard.iter().any(|e| e.starts_with("activated"));
        assert!(!activated, "native: {native}, {heard:?}");
    }
}

/// Logs a surface's presses as `name Down` and so on.
fn heard(name: &'static str) -> impl Fn(PointerEvent) + 'static {
    move |e| log(format!("{name} {:?} {}", e.phase, e.click_count))
}

fn a_tap_is_one_press_for_what_is_topmost() {
    let mut d = boot(|| {
        let part = || Surface::new().width(120.0).height(40.0);
        let inner = part().on_click(|| log("inner"));
        let around = Surface::new().padding(10.0).child(inner);
        let field = Surface::new().padding(10.0).child(Button::new("Go"));
        Column::new()
            .align(Align::Start)
            .child(part().on_click(|| log("plain")))
            .child(
                part()
                    .on_click(|| log("events"))
                    .on_pointer(heard("events")),
            )
            .child(
                around
                    .on_click(|| log("around"))
                    .on_pointer(heard("around")),
            )
            .child(field.on_click(|| log("field")).on_pointer(heard("field")))
            .into()
    });
    tap(&mut d, (60.0, 20.0));
    assert_eq!(logged(), ["plain"]);
    tap(&mut d, (60.0, 60.0));
    assert_eq!(logged(), ["events Down 1", "events Up 1", "events"]);
    tap(&mut d, (60.0, 110.0));
    assert_eq!(logged(), ["inner"]);
    tap(&mut d, (4.0, 110.0));
    assert_eq!(logged(), ["around Down 1", "around Up 1", "around"]);
    // The button takes its own.
    let go = middle(&d, text(&d, "Go"));
    tap(&mut d, go);
    assert_eq!(logged(), [""; 0]);
    // Let go elsewhere: no click. (Not a double one, either.)
    wait(&mut d, LONG);
    touch(&mut d, TouchStep::Begin, (60.0, 60.0));
    touch(&mut d, TouchStep::End, (60.0, 200.0));
    d.pump(SETTLE);
    assert_eq!(logged(), ["events Down 1", "events Up 1"]);
}

/// A slider's surface in a scrolled column.
fn slider_in_a_scroll() -> GtkTestDriver {
    boot(|| {
        let slider = Surface::new().width(200.0).height(60.0);
        let pressed = Surface::new().width(200.0).height(60.0);
        let more = Surface::new().width(200.0).height(900.0);
        let column = Column::new()
            .child(slider.on_pointer(heard("slider")))
            .child(pressed.on_pointer_events(PointerMask::PRESS, heard("card")))
            .child(Text::new("below"))
            .child(more);
        Scroll::new(column).grow().into()
    })
}

fn a_drag_across_a_scrolling_view_is_the_widgets() {
    let mut d = slider_in_a_scroll();
    let below = text(&d, "below");
    let before = middle(&d, below);
    pan(&mut d, (40.0, 30.0), (140.0, 34.0));
    let heard = logged();
    assert_eq!(heard.first().map(String::as_str), Some("slider Down 1"));
    assert_eq!(heard.last().map(String::as_str), Some("slider Up 1"));
    let moves = heard.iter().filter(|e| e.contains("Move")).count();
    assert!(moves >= 5 && heard.len() == moves + 2, "{heard:?}");
    assert_eq!(middle(&d, below), before, "nothing scrolled");
    // Once it is the slider's, it stays so, whichever way it turns.
    touch(&mut d, TouchStep::Begin, (40.0, 50.0));
    let across = (1..=5).map(|i| (40.0 + 12.0 * i as f32, 50.0));
    let up = (1..=8).map(|i| (100.0, 50.0 - 6.0 * i as f32));
    for at in across.chain(up) {
        touch(&mut d, TouchStep::Move, at);
        wait(&mut d, Duration::from_millis(16));
    }
    touch(&mut d, TouchStep::End, (100.0, 2.0));
    wait(&mut d, SETTLE);
    assert_eq!(logged().last().map(String::as_str), Some("slider Up 1"));
    assert_eq!(middle(&d, below), before, "nothing scrolled");
    // Down the page it scrolls, and the slider hears nothing.
    pan(&mut d, (40.0, 50.0), (44.0, 0.0));
    assert_eq!(logged(), [""; 0]);
    assert!(middle(&d, below).1 < before.1 - 20.0, "it scrolled");
}

fn a_held_finger_presses() {
    let mut d = slider_in_a_scroll();
    let below = text(&d, "below");
    let before = middle(&d, below);
    // Held, the slider keeps the finger wherever it goes.
    touch(&mut d, TouchStep::Begin, (40.0, 50.0));
    assert_eq!(logged(), [""; 0], "it may scroll yet");
    wait(&mut d, LONG);
    assert_eq!(logged(), ["slider Down 1"]);
    for y in [40.0, 20.0, 5.0] {
        touch(&mut d, TouchStep::Move, (40.0, y));
    }
    touch(&mut d, TouchStep::End, (40.0, 5.0));
    wait(&mut d, SETTLE);
    let said = logged();
    assert_eq!(said.last().map(String::as_str), Some("slider Up 1"));
    assert_eq!(middle(&d, below), before, "nothing scrolled");
    // So does what takes no drags: GTK scrolls with no finger it held still.
    touch(&mut d, TouchStep::Begin, (40.0, 110.0));
    wait(&mut d, LONG);
    assert_eq!(logged(), ["card Down 1"]);
    for i in 1..=8 {
        touch(&mut d, TouchStep::Move, (40.0, 110.0 - 12.0 * i as f32));
        wait(&mut d, Duration::from_millis(16));
    }
    touch(&mut d, TouchStep::End, (40.0, 14.0));
    wait(&mut d, SETTLE);
    assert_eq!(logged(), ["card Up 1"]);
    assert_eq!(middle(&d, below), before, "nothing scrolled");
    // With nothing to scroll the press comes at once, and a menu's long press
    // takes the finger from it.
    let mut d = boot(|| {
        let menu = || Menu::new("Card").item(MenuItem::new("Open", || log("open")));
        let card = Surface::new().height(60.0).on_click(|| log("card"));
        card.on_pointer(heard("card")).context_menu(menu).into()
    });
    touch(&mut d, TouchStep::Begin, (40.0, 30.0));
    assert_eq!(logged(), ["card Down 1"]);
    wait(&mut d, LONG);
    assert_eq!(logged(), ["card Cancel 0"]);
    assert!(d.context_menu().is_some());
    touch(&mut d, TouchStep::End, (40.0, 30.0));
    wait(&mut d, SETTLE);
    assert_eq!(logged(), [""; 0]);
    // In a scrolled view it has the finger too, whatever is dragged there.
    drop(d);
    let mut d = boot(|| {
        let menu = || Menu::new("Card").item(MenuItem::new("Open", || log("open")));
        let card = Surface::new().height(60.0).on_pointer(heard("card"));
        let more = Surface::new().height(900.0);
        let column = Column::new().child(card.context_menu(menu)).child(more);
        Scroll::new(column).grow().into()
    });
    touch(&mut d, TouchStep::Begin, (40.0, 30.0));
    wait(&mut d, LONG);
    touch(&mut d, TouchStep::End, (40.0, 30.0));
    wait(&mut d, SETTLE);
    assert!(d.context_menu().is_some());
    assert_eq!(logged(), [""; 0]);
}

/// The widget under the finger goes with the press: the next tap counts.
fn a_widget_gone_under_the_finger_leaves_the_next_tap() {
    let shown = signal(true);
    let mut d = boot(move || {
        let gone = move |e: PointerEvent| {
            log(format!("gone {:?}", e.phase));
            shown.set(false);
        };
        let first = move || match shown.get() {
            true => Surface::new().height(60.0).on_pointer(gone).into(),
            false => Text::new("gone").into(),
        };
        let stays = Surface::new().height(60.0).on_pointer(heard("stays"));
        Column::new().child(stays).child(Dyn::new(first)).into()
    });
    touch(&mut d, TouchStep::Begin, (40.0, 90.0));
    d.pump(SETTLE);
    touch(&mut d, TouchStep::End, (40.0, 90.0));
    d.pump(SETTLE);
    assert_eq!(logged(), ["gone Down"]);
    tap(&mut d, (40.0, 30.0));
    assert_eq!(logged(), ["stays Down 1", "stays Up 1"]);
}

/// A slider in a native table's row holds the row while a finger has it, as
/// it does for the mouse.
fn a_slider_in_a_table_holds_its_row() {
    let mut d = boot(|| {
        let row = |i: &u32| ListRow::new(format!("Row {i}")).accessory(Slider::new(0.0, 1.0));
        List::new(|| (0..40u32).collect(), |i| *i, row)
            .build_rows(BuildRows::Visible)
            .into()
    });
    let slider = find(&d, |d, id| d.widgets().contains(&(id, WidgetKind::Slider)));
    let at = middle(&d, slider);
    let held = |d: &GtkTestDriver| -> Vec<bool> {
        let held = |e: Event| match e {
            Event::RowHeld { held, .. } => Some(held),
            _ => None,
        };
        d.events().into_iter().filter_map(held).collect()
    };
    d.clear_events();
    touch(&mut d, TouchStep::Begin, at);
    d.pump(SETTLE);
    assert_eq!(held(&d), [true]);
    touch(&mut d, TouchStep::End, at);
    d.pump(SETTLE);
    assert_eq!(held(&d), [true, false]);
}

fn taps_and_pans_on_a_cell_grid() {
    let grid = CellGridHandle::new();
    let shown = grid.clone();
    let mut d = boot(move || {
        let size = GridSize::Fixed {
            columns: 30,
            rows: 10,
        };
        let view = CellGrid::new(&shown).size(size);
        view.history(History::Lines(100)).into()
    });
    let rows = grid.size().rows;
    grid.update(|frame| {
        for line in 0..60 {
            frame.put(rows - 1, 0, &format!("line {line:02}"), CellStyle::new());
            frame.scroll(0..rows, 1);
        }
    });
    d.flush();
    d.pump(SETTLE);
    let phases = |d: &GtkTestDriver| -> Vec<PointerPhase> {
        let mut all = d.events();
        all.retain(|e| matches!(e, Event::Pointer(_)));
        let phase = |e: Event| match e {
            Event::Pointer(e) => e.phase,
            _ => unreachable!(),
        };
        all.into_iter().map(phase).collect()
    };
    let id = find(&d, |d, id| {
        d.widgets().contains(&(id, WidgetKind::CellGrid))
    });
    let top = |d: &GtkTestDriver| d.cells(id).expect("a grid").top_line;
    let end = top(&d);
    d.clear_events();
    tap(&mut d, (40.0, 80.0));
    assert_eq!(phases(&d), [PointerPhase::Down, PointerPhase::Up]);
    assert_eq!(d.focused(), Some(id));
    d.clear_events();
    pan(&mut d, (10.0, 80.0), (90.0, 82.0));
    let heard = phases(&d);
    assert_eq!(heard.first(), Some(&PointerPhase::Down));
    assert_eq!(heard.last(), Some(&PointerPhase::Up));
    assert!(heard.len() > 5, "{heard:?}");
    let selected = grid.selected_text().unwrap_or_default();
    assert!(selected.contains("ne"), "{selected:?}");
    d.clear_events();
    pan(&mut d, (40.0, 30.0), (40.0, 130.0));
    assert_eq!(phases(&d), []);
    assert!(top(&d) + 2 < end, "it scrolled");
}

fn disable(d: &mut GtkTestDriver, which: impl Fn(&GtkTestDriver, WidgetId) -> bool) {
    let (id, prop) = (find(d, which), Prop::Enabled(false));
    d.apply_mutations(vec![Mutation::SetProp { id, prop }]);
}

fn nothing_disabled_or_covered_takes_a_tap() {
    let mut d = rows(|list| list);
    let row = middle(&d, text(&d, "Row 2"));
    tap(&mut d, row);
    assert_eq!(logged(), [""; 0], "a disabled row");
    // What is disabled keeps its place: nothing around it or beneath hears
    // of a tap there. A label lets one through to what is beneath.
    let mut d = boot(|| {
        let part = |name: &'static str| Surface::new().height(60.0).on_click(move || log(name));
        let up = Edges {
            top: -60.0,
            ..Edges::default()
        };
        let label = Text::new("Label").height(60.0).tooltip("Over");
        Column::new()
            .child(part("around").child(part("inner").height(50.0)))
            .child(part("beneath"))
            .child(part("over").height(58.0).margin(up))
            .child(part("lettered"))
            .child(label.margin(up))
            .into()
    });
    for height in [50.0, 58.0] {
        let id = |d: &GtkTestDriver, id| {
            d.snapshot(id)
                .is_some_and(|s| (s.frame.height - height).abs() < 0.5)
        };
        disable(&mut d, id);
    }
    tap(&mut d, (20.0, 30.0));
    tap(&mut d, (20.0, 90.0));
    assert_eq!(logged(), [""; 0], "disabled surfaces");
    tap(&mut d, (20.0, 150.0));
    assert_eq!(logged(), ["lettered"]);
    let grid = CellGridHandle::new();
    let mut d = boot(move || CellGrid::new(&grid).into());
    disable(&mut d, |d, id| {
        d.widgets().contains(&(id, WidgetKind::CellGrid))
    });
    d.clear_events();
    tap(&mut d, (20.0, 30.0));
    let any = |events: Vec<Event>| events.iter().any(|e| matches!(e, Event::Pointer(_)));
    assert!(!any(d.events()), "a disabled cell grid");
    let mut d = boot(|| {
        let part = || Surface::new().height(60.0);
        let cover = || {
            show_modal_overlay(OverlayPlacement::Center, || Text::new("Notice").into());
        };
        Column::new()
            .child(part().on_click(|| log("under")).on_pointer(heard("under")))
            .child(part().on_click(cover))
            .into()
    });
    tap(&mut d, (20.0, 30.0));
    assert_eq!(logged(), ["under Down 1", "under Up 1", "under"]);
    tap(&mut d, (20.0, 90.0));
    text(&d, "Notice");
    tap(&mut d, (20.0, 30.0));
    assert_eq!(logged(), [""; 0], "behind a dialog");
}

/// A list that hangs from a control over a surface has the taps on it.
fn a_tap_in_a_list_is_not_the_surfaces_under_it() {
    let chosen = signal(0usize);
    let mut d = boot(move || {
        let options = ["One", "Two", "Three"];
        let pad = Surface::new().height(240.0).on_click(|| log("pad"));
        Column::new()
            .child(Select::new(options).bind(chosen))
            .child(pad.on_pointer(heard("pad")))
            .into()
    });
    let select = find(&d, |d, id| d.widgets().contains(&(id, WidgetKind::Select)));
    let down = super::behind::find(&d.native_widget(select).unwrap(), &|w| {
        w.is::<gtk4::DropDown>()
    });
    let down = down.and_downcast::<gtk4::DropDown>().expect("a drop down");
    down.emit_activate();
    wait(&mut d, SETTLE);
    let list = down.last_child().expect("its list");
    let row = super::behind::find(&list, &|w| {
        w.downcast_ref::<gtk4::Label>()
            .is_some_and(|l| l.text() == "Three")
    });
    let row = row.expect("its row");
    let at = (row.width() as f32 / 2.0, row.height() as f32 / 2.0);
    for step in [TouchStep::Begin, TouchStep::End] {
        d.touch_widget(&row, 1, step, at).expect("a touch");
    }
    wait(&mut d, SETTLE);
    assert_eq!(logged(), [""; 0]);
    assert_eq!(chosen.get_untracked(), 2, "the tap chose it");
}

/// A long press on a row with no menu is a tap, as GTK has it.
fn a_long_press_with_no_menu_is_a_tap() {
    let mut d = boot(|| {
        let row = |i: &u32| ListRow::new(format!("Row {i}"));
        List::new(|| (0..40u32).collect(), |i| *i, row)
            .build_rows(BuildRows::Visible)
            .selection(signal(None))
            .activation(Activation::SingleClick)
            .on_activate(|rows| log(format!("activated {rows:?}")))
            .into()
    });
    touch(&mut d, TouchStep::Begin, (100.0, 60.0));
    wait(&mut d, LONG);
    touch(&mut d, TouchStep::End, (100.0, 60.0));
    wait(&mut d, SETTLE);
    assert_eq!(logged(), ["activated [1]"]);
}

/// One finger holds a button while another taps the next one. A dialog comes
/// and goes, and the first lifts: no click.
fn a_dialog_ends_each_finger() {
    let mut driver = boot(|| {
        let first = Button::new("First").on_click(|| log("first"));
        let second = Button::new("Second").on_click(|| log("second"));
        let open = Button::new("Open").on_click(|| {
            let shown = show_modal_overlay(OverlayPlacement::Center, || Text::new("Notice").into());
            SHOWN.set(Some(shown));
        });
        Column::new().child(first).child(second).child(open).into()
    });
    let button = |driver: &GtkTestDriver, n: usize| {
        let all = driver.widgets().into_iter();
        let mut all = all.filter(|(_, kind)| *kind == WidgetKind::Button);
        all.nth(n).expect("a button").0
    };
    let first = middle(&driver, button(&driver, 0));
    let second = middle(&driver, button(&driver, 1));
    let open = button(&driver, 2);
    for dialog in [false, true] {
        driver.touch(W, 1, TouchStep::Begin, first).unwrap();
        driver.touch(W, 2, TouchStep::Begin, second).unwrap();
        driver.touch(W, 2, TouchStep::End, second).unwrap();
        driver.pump(SETTLE);
        if dialog {
            driver.perform(open, NativeAction::Click);
            driver.pump(SETTLE);
            SHOWN.take().expect("a dialog").close();
            driver.flush();
            driver.pump(SETTLE);
        }
        driver.touch(W, 1, TouchStep::End, first).unwrap();
        driver.pump(SETTLE);
        let clicked = logged();
        assert_eq!(clicked.contains(&"first".into()), !dialog, "{clicked:?}");
    }
}

/// In something that scrolls, the press is told as the finger lifts. A dialog
/// that has come and gone by then, or does at one of the tap's own events,
/// has ended it.
fn a_dialog_that_comes_and_goes_ends_a_tap() {
    thread_local! {
        static AT: RefCell<String> = const { RefCell::new(String::new()) };
    }
    fn flash() {
        let gone = |has: bool| {
            if let Some(shown) = SHOWN.take().filter(|_| has) {
                shown.close();
                log("gone");
            }
        };
        let content = move || TextInput::new().on_focus(gone).into();
        let shown = show_modal_overlay(OverlayPlacement::Center, content);
        SHOWN.set(Some(shown));
    }
    let mut d = boot(|| {
        let card = Surface::new().width(200.0).height(60.0);
        let card = card.on_click(|| log("clicked")).on_pointer(|e| {
            let phase = format!("{:?}", e.phase);
            log(phase.clone());
            if AT.with_borrow(|at| *at == phase) {
                flash();
            }
        });
        let open = Button::new("Open").on_click(flash);
        let more = Surface::new().width(200.0).height(900.0);
        let column = Column::new().child(card).child(open).child(more);
        Scroll::new(column).grow().into()
    });
    let open = text(&d, "Open");
    tap(&mut d, (40.0, 30.0));
    assert_eq!(logged(), ["Down", "Up", "clicked"]);
    wait(&mut d, LONG);
    // While the press waits.
    touch(&mut d, TouchStep::Begin, (40.0, 30.0));
    d.perform(open, NativeAction::Click);
    wait(&mut d, Duration::from_millis(100));
    touch(&mut d, TouchStep::End, (40.0, 30.0));
    wait(&mut d, LONG);
    assert_eq!(logged(), ["gone"]);
    for (at, heard) in [
        ("Down", &["Down", "Cancel", "gone"][..]),
        ("Up", &["Down", "Up", "gone"]),
    ] {
        AT.set(at.into());
        tap(&mut d, (40.0, 30.0));
        wait(&mut d, LONG);
        let mut all = logged();
        all.sort_by_key(|e| e == "gone");
        assert_eq!(all, heard, "a dialog at {at}");
    }
    AT.take();
    tap(&mut d, (40.0, 30.0));
    assert_eq!(logged(), ["Down", "Up", "clicked"], "the next is a tap");
}

/// The list of a drop-down has a surface of its own: a place in it is none in
/// the window, where something else would be.
fn a_tap_in_an_open_list_is_not_the_windows() {
    fn list(widget: &gtk4::Widget) -> Option<gtk4::Widget> {
        if widget.is::<gtk4::Popover>() {
            return Some(widget.clone());
        }
        std::iter::successors(widget.first_child(), |w| w.next_sibling()).find_map(|w| list(&w))
    }
    let mut d = boot(|| {
        let card = Surface::new().width(300.0).height(200.0);
        let choice = Select::new(["One", "Two", "Three"]).selected(|| 0);
        Column::new()
            .child(card.on_pointer(heard("card")))
            .child(choice.on_select(|i| log(format!("chose {i}"))))
            .into()
    });
    let choice = find(&d, |d, id| d.widgets().contains(&(id, WidgetKind::Select)));
    let list = list(&d.native_widget(choice).expect("the drop-down")).expect("its list");
    let at = middle(&d, choice);
    tap(&mut d, at);
    wait(&mut d, SETTLE);
    assert!(list.is_mapped(), "a tap opens it");
    let (x, y) = (list.width() as f32 / 2.0, list.height() as f32 / 2.0);
    for step in [TouchStep::Begin, TouchStep::End] {
        d.touch_widget(&list, 1, step, (x, y)).expect("a touch");
    }
    wait(&mut d, SETTLE);
    assert_eq!(logged(), ["chose 1"]);
}

fn only_the_first_finger_counts() {
    let mut d = boot(|| {
        let part = |name: &'static str| Surface::new().height(60.0).on_pointer(heard(name));
        Column::new().child(part("one")).child(part("two")).into()
    });
    d.touch(W, 1, TouchStep::Begin, (50.0, 30.0)).unwrap();
    d.touch(W, 2, TouchStep::Begin, (50.0, 90.0)).unwrap();
    d.touch(W, 2, TouchStep::End, (50.0, 90.0)).unwrap();
    d.pump(SETTLE);
    // Nor does the mouse, meanwhile.
    let one = find(&d, |d, id| {
        d.snapshot(id).is_some_and(|s| s.frame.height == 60.0)
    });
    d.pointer_move(one, 20.0, 20.0).unwrap();
    d.pointer_move(one, 30.0, 20.0).unwrap();
    d.pointer_button(1, true).unwrap();
    d.pointer_button(1, false).unwrap();
    // On the other widget neither.
    d.pointer_move(one, 30.0, 90.0).unwrap();
    d.pointer_button(1, true).unwrap();
    d.pointer_button(1, false).unwrap();
    d.pump(SETTLE);
    assert_eq!(logged(), ["one Down 1"]);
    d.touch(W, 1, TouchStep::End, (50.0, 30.0)).unwrap();
    d.pump(SETTLE);
    assert_eq!(logged(), ["one Up 1"]);
    tap(&mut d, (50.0, 90.0));
    assert_eq!(logged(), ["two Down 1", "two Up 1"]);
    // Nor a finger, while the mouse has the first.
    d.pointer_move(one, 30.0, 20.0).unwrap();
    d.pointer_button(1, true).unwrap();
    tap(&mut d, (50.0, 90.0));
    assert_eq!(logged(), ["one Down 1"]);
    d.pointer_button(1, false).unwrap();
    d.pump(SETTLE);
    assert_eq!(logged(), ["one Up 1"]);
    // The mouse is taken away, and the finger goes on.
    wait(&mut d, LONG);
    d.touch(W, 1, TouchStep::Begin, (50.0, 30.0)).unwrap();
    d.pump(SETTLE);
    d.pointer_cancel(W).unwrap();
    d.touch(W, 1, TouchStep::End, (50.0, 30.0)).unwrap();
    d.pump(SETTLE);
    assert_eq!(logged(), ["one Down 1", "one Up 1"]);
}

/// So for what only has clicks, for a cell grid, and for a finger that waits:
/// the mouse has gone by the time that lifts.
fn one_press_at_a_time_of_every_kind() {
    let mut d = boot(|| {
        let part = |name: &'static str| Surface::new().height(60.0).on_click(move || log(name));
        let grid = CellGrid::new(&CellGridHandle::new()).height(60.0);
        let column = Column::new().child(part("one")).child(part("two"));
        column.child(grid).into()
    });
    let one = of_height(&d, 60.0);
    let presses = |d: &GtkTestDriver| pointer_events(d).len();
    for (finger, mouse) in [(30.0, 90.0), (90.0, 30.0), (30.0, 150.0), (150.0, 30.0)] {
        for finger_first in [true, false] {
            let case = format!("{finger} {mouse} {finger_first}");
            d.pointer_move(one, 40.0, mouse).unwrap();
            d.clear_events();
            if finger_first {
                touch(&mut d, TouchStep::Begin, (40.0, finger));
                d.pointer_button(1, true).unwrap();
                d.pointer_button(1, false).unwrap();
                touch(&mut d, TouchStep::End, (40.0, finger));
            } else {
                d.pointer_button(1, true).unwrap();
                tap(&mut d, (40.0, finger));
                d.pointer_button(1, false).unwrap();
            }
            d.pump(SETTLE);
            let (first, second) = match finger_first {
                true => (finger, mouse),
                false => (mouse, finger),
            };
            let on_grid = if first > 120.0 { 2 } else { 0 };
            assert_eq!(presses(&d), on_grid, "{case}, {second}");
            let heard = logged();
            assert_eq!(heard.len(), 1 - on_grid / 2, "{case}: {heard:?}");
            wait(&mut d, LONG);
        }
    }
    let mut d = boot(|| {
        let part = |name: &'static str| Surface::new().height(60.0).on_click(move || log(name));
        let more = Surface::new().height(900.0);
        let column = Column::new().child(part("one")).child(part("two"));
        Scroll::new(column.child(more)).grow().into()
    });
    let one = of_height(&d, 60.0);
    d.pointer_move(one, 40.0, 30.0).unwrap();
    d.pointer_button(1, true).unwrap();
    touch(&mut d, TouchStep::Begin, (40.0, 90.0));
    d.pointer_button(1, false).unwrap();
    d.pump(SETTLE);
    touch(&mut d, TouchStep::End, (40.0, 90.0));
    d.pump(SETTLE);
    assert_eq!(logged(), ["one"], "it came while the mouse had one");
}

fn of_height(d: &GtkTestDriver, height: f32) -> WidgetId {
    find(d, |d, id| {
        d.snapshot(id)
            .is_some_and(|s| (s.frame.height - height).abs() < 0.5)
    })
}

/// What was pressed goes for good: nothing more is told of it, and another
/// can be pressed at once.
fn a_press_whose_widget_goes_is_over() {
    for on_grid in [false, true] {
        for mouse in [false, true] {
            let mut d = boot(move || {
                let shown = signal(true);
                let first = move || match (shown.get(), on_grid) {
                    (false, _) => Text::new("gone").height(60.0).into(),
                    (_, true) => CellGrid::new(&CellGridHandle::new()).height(60.0).into(),
                    (_, false) => Surface::new().height(60.0).on_pointer(heard("goes")).into(),
                };
                let stays = Surface::new().height(60.0).on_pointer(heard("stays"));
                let go = Button::new("Go").on_click(move || shown.set(false));
                let column = Column::new().child(Dyn::new(first)).child(stays);
                column.child(go).into()
            });
            let case = format!("grid: {on_grid}, mouse: {mouse}");
            let go = text(&d, "Go");
            d.pointer_move(go, 40.0, -90.0).unwrap();
            d.clear_events();
            match mouse {
                true => d.pointer_button(1, true).unwrap(),
                false => touch(&mut d, TouchStep::Begin, (40.0, 30.0)),
            }
            d.pump(SETTLE);
            d.perform(go, NativeAction::Click);
            d.pump(SETTLE);
            text(&d, "gone");
            match mouse {
                true => d.pointer_button(1, false).unwrap(),
                false => touch(&mut d, TouchStep::End, (40.0, 30.0)),
            }
            d.pump(SETTLE);
            let phases: Vec<_> = pointer_events(&d).into_iter().map(|(p, _)| p).collect();
            assert_eq!(phases, [PointerPhase::Down], "{case}");
            logged();
            tap(&mut d, (40.0, 90.0));
            assert_eq!(logged(), ["stays Down 1", "stays Up 1"], "{case}");
        }
    }
}

/// A surface in a row of a native table has the tap on it: the row, which
/// GTK selects as the finger lifts, is around it.
fn a_tap_on_a_surface_in_a_tables_row_is_its() {
    let mut d = boot(|| {
        let row = |i: &u32| {
            let part = Surface::new().width(40.0).height(20.0);
            ListRow::new(format!("Row {i}")).accessory(part.on_click(|| log("part")))
        };
        List::new(|| (0..40u32).collect(), |i| *i, row)
            .build_rows(BuildRows::Visible)
            .selection(signal(None))
            .into()
    });
    let part = of_height(&d, 20.0);
    let at = middle(&d, part);
    tap(&mut d, at);
    assert_eq!(logged(), ["part"]);
}

fn finger(d: &mut GtkTestDriver, finger: i32, step: TouchStep, at: (f32, f32)) {
    d.touch(W, finger, step, at).expect("a touch");
}

/// A second finger beside the first does nothing, and the first goes on, also
/// if something that scrolls has taken it.
fn two_fingers_on_one_widget() {
    use TouchStep::{Begin, End, Move};
    let mut d = boot(|| {
        let pad = Surface::new().height(100.0).on_click(|| log("click"));
        pad.on_pointer(heard("pad")).into()
    });
    finger(&mut d, 1, Begin, (50.0, 30.0));
    finger(&mut d, 2, Begin, (90.0, 40.0));
    finger(&mut d, 2, Move, (120.0, 60.0));
    d.pump(SETTLE);
    assert_eq!(logged(), ["pad Down 1"], "the second comes");
    finger(&mut d, 1, Move, (80.0, 30.0));
    finger(&mut d, 2, End, (120.0, 60.0));
    finger(&mut d, 1, End, (80.0, 30.0));
    d.pump(SETTLE);
    assert_eq!(logged(), ["pad Move 0", "pad Up 1", "click"]);
    // The first goes first.
    wait(&mut d, LONG);
    finger(&mut d, 1, Begin, (50.0, 30.0));
    finger(&mut d, 2, Begin, (90.0, 40.0));
    finger(&mut d, 1, End, (50.0, 30.0));
    d.pump(SETTLE);
    assert_eq!(logged(), ["pad Down 1", "pad Up 1", "click"]);
    finger(&mut d, 2, End, (90.0, 40.0));
    d.pump(SETTLE);
    assert_eq!(logged(), [""; 0], "the second was none");
    wait(&mut d, LONG);
    tap(&mut d, (50.0, 30.0));
    assert_eq!(logged(), ["pad Down 1", "pad Up 1", "click"]);
    // The system takes one of two away.
    wait(&mut d, LONG);
    finger(&mut d, 1, Begin, (50.0, 30.0));
    finger(&mut d, 2, Begin, (90.0, 40.0));
    d.touch_cancelled(W, 2);
    d.pump(SETTLE);
    assert_eq!(logged(), ["pad Down 1"], "the second is cancelled");
    d.touch_cancelled(W, 1);
    d.pump(SETTLE);
    assert_eq!(logged(), ["pad Cancel 0"]);
    finger(&mut d, 1, End, (50.0, 30.0));
    d.pump(SETTLE);
    assert_eq!(logged(), [""; 0]);
    // One that scrolls is down still.
    drop(d);
    let mut d = slider_in_a_scroll();
    let below = text(&d, "below");
    let before = middle(&d, below);
    finger(&mut d, 1, Begin, (40.0, 110.0));
    for i in 1..=6 {
        finger(&mut d, 1, Move, (40.0, 110.0 - 4.0 * i as f32));
        wait(&mut d, Duration::from_millis(16));
    }
    let moved = middle(&d, below);
    assert!(moved.1 < before.1 - 3.0, "it scrolls: {before:?} {moved:?}");
    finger(&mut d, 2, Begin, (150.0, 10.0));
    finger(&mut d, 2, End, (150.0, 10.0));
    d.pump(SETTLE);
    assert_eq!(logged(), [""; 0], "a second beside one that scrolls");
    for i in 1..=6 {
        finger(&mut d, 1, Move, (40.0, 86.0 - 5.0 * i as f32));
        wait(&mut d, Duration::from_millis(16));
    }
    let further = middle(&d, below);
    assert!(further.1 < moved.1 - 15.0, "on: {moved:?} {further:?}");
    finger(&mut d, 1, End, (40.0, 56.0));
    wait(&mut d, LONG);
    tap(&mut d, (150.0, 10.0));
    assert_eq!(logged(), ["card Down 1", "card Up 1"], "where it is now");
}

/// Nor does it end the wait for a menu.
fn a_second_finger_leaves_a_long_press() {
    let open = |rows: Vec<u32>| Menu::new("Row").item(MenuItem::new(format!("{rows:?}"), || {}));
    let mut d = rows(move |list| list.context_menu(open));
    let row = middle(&d, text(&d, "Row 1"));
    for lifts in [true, false] {
        finger(&mut d, 1, TouchStep::Begin, row);
        finger(&mut d, 2, TouchStep::Begin, (row.0 + 50.0, row.1));
        if lifts {
            finger(&mut d, 2, TouchStep::End, (row.0 + 50.0, row.1));
        }
        wait(&mut d, LONG);
        assert_eq!(d.context_menu_lines(), ["[1]"], "lifts: {lifts}");
        finger(&mut d, 1, TouchStep::End, row);
        if !lifts {
            finger(&mut d, 2, TouchStep::End, (row.0 + 50.0, row.1));
        }
        d.choose_context_menu_item(&["[1]"]).expect("the item");
        wait(&mut d, LONG);
    }
}

/// The first to press a widget has it until it lets go, and the other does
/// nothing there meanwhile.
fn a_finger_and_the_mouse_on_one_widget() {
    for events in [true, false] {
        let mut d = boot(move || {
            let pad = Surface::new().height(100.0).on_click(|| log("click"));
            match events {
                true => pad.on_pointer(heard("pad")).into(),
                false => pad.into(),
            }
        });
        let pad = find(&d, |d, id| {
            d.snapshot(id).is_some_and(|s| s.frame.height == 100.0)
        });
        let whole = |count: usize| -> Vec<String> {
            let all = match events {
                true => vec![format!("pad Down {count}"), format!("pad Up {count}")],
                false => vec![],
            };
            all.into_iter().chain(["click".to_string()]).collect()
        };
        d.pointer_move(pad, 100.0, 50.0).unwrap();
        d.pointer_button(1, true).unwrap();
        touch(&mut d, TouchStep::Begin, (40.0, 30.0));
        touch(&mut d, TouchStep::End, (40.0, 30.0));
        d.pump(SETTLE);
        d.pointer_button(1, false).unwrap();
        d.pump(SETTLE);
        assert_eq!(logged(), whole(1), "the mouse first, events: {events}");
        // The mouse goes first, and the finger that came meanwhile stays none.
        wait(&mut d, LONG);
        d.pointer_button(1, true).unwrap();
        touch(&mut d, TouchStep::Begin, (40.0, 30.0));
        d.pointer_button(1, false).unwrap();
        touch(&mut d, TouchStep::End, (40.0, 30.0));
        d.pump(SETTLE);
        assert_eq!(logged(), whole(1), "the finger last, events: {events}");
        wait(&mut d, LONG);
        touch(&mut d, TouchStep::Begin, (40.0, 30.0));
        d.pointer_move(pad, 110.0, 50.0).unwrap();
        d.pointer_button(1, true).unwrap();
        d.pointer_move(pad, 120.0, 50.0).unwrap();
        d.pointer_button(1, false).unwrap();
        d.pump(SETTLE);
        touch(&mut d, TouchStep::End, (40.0, 30.0));
        d.pump(SETTLE);
        assert_eq!(logged(), whole(1), "the finger first, events: {events}");
    }
}

fn pointer_events(d: &GtkTestDriver) -> Vec<(PointerPhase, (f32, f32))> {
    let pointer = |e: Event| match e {
        Event::Pointer(e) => Some((e.phase, (e.x, e.y))),
        _ => None,
    };
    d.events().into_iter().filter_map(pointer).collect()
}

fn the_grid(d: &GtkTestDriver) -> WidgetId {
    find(d, |d, id| d.widgets().contains(&(id, WidgetKind::CellGrid)))
}

fn a_finger_and_the_mouse_on_one_grid() {
    let mut d = boot(|| CellGrid::new(&CellGridHandle::new()).into());
    let id = the_grid(&d);
    let phases = |d: &GtkTestDriver| -> Vec<PointerPhase> {
        pointer_events(d)
            .into_iter()
            .map(|(phase, _)| phase)
            .collect()
    };
    d.pointer_move(id, 100.0, 50.0).unwrap();
    d.clear_events();
    d.pointer_button(1, true).unwrap();
    touch(&mut d, TouchStep::Begin, (40.0, 30.0));
    touch(&mut d, TouchStep::End, (40.0, 30.0));
    d.pointer_button(1, false).unwrap();
    d.pump(SETTLE);
    assert_eq!(phases(&d), [PointerPhase::Down, PointerPhase::Up]);
    wait(&mut d, LONG);
    d.clear_events();
    touch(&mut d, TouchStep::Begin, (40.0, 30.0));
    d.pointer_move(id, 120.0, 90.0).unwrap();
    d.pointer_button(1, true).unwrap();
    d.pointer_move(id, 150.0, 90.0).unwrap();
    d.pointer_button(1, false).unwrap();
    d.pump(SETTLE);
    assert_eq!(phases(&d), [PointerPhase::Down], "the mouse meanwhile");
    touch(&mut d, TouchStep::Move, (70.0, 30.0));
    touch(&mut d, TouchStep::End, (70.0, 30.0));
    d.pump(SETTLE);
    let heard = pointer_events(&d);
    let last = heard.last().expect("an event");
    assert_eq!(last.0, PointerPhase::Up);
    assert!((last.1 .0 - 70.0).abs() < 1.0, "{heard:?}");
    assert_eq!(heard.len(), 3, "{heard:?}");
}

/// Of a slider in a table's row: another finger, another button or the other
/// device comes and goes meanwhile.
fn a_row_is_held_by_the_input_that_took_it() {
    let mut d = boot(|| {
        let row = |i: &u32| ListRow::new(format!("Row {i}")).accessory(Slider::new(0.0, 1.0));
        List::new(|| (0..40u32).collect(), |i| *i, row)
            .build_rows(BuildRows::Visible)
            .into()
    });
    let slider = find(&d, |d, id| d.widgets().contains(&(id, WidgetKind::Slider)));
    let at = middle(&d, slider);
    let held = |d: &GtkTestDriver| -> Vec<bool> {
        let held = |e: Event| match e {
            Event::RowHeld { held, .. } => Some(held),
            _ => None,
        };
        d.events().into_iter().filter_map(held).collect()
    };
    let elsewhere = (20.0, at.1 + 90.0);
    d.clear_events();
    finger(&mut d, 1, TouchStep::Begin, at);
    finger(&mut d, 2, TouchStep::Begin, elsewhere);
    finger(&mut d, 2, TouchStep::End, elsewhere);
    d.pump(SETTLE);
    assert_eq!(held(&d), [true], "another finger");
    finger(&mut d, 1, TouchStep::End, at);
    d.pump(SETTLE);
    assert_eq!(held(&d), [true, false]);
    d.clear_events();
    let handle = d.snapshot(slider).unwrap().frame;
    let (x, y) = (handle.width / 2.0, handle.height / 2.0);
    d.pointer_move(slider, x, y).unwrap();
    d.pointer_button(1, true).unwrap();
    finger(&mut d, 1, TouchStep::Begin, elsewhere);
    finger(&mut d, 1, TouchStep::End, elsewhere);
    d.pump(SETTLE);
    assert_eq!(held(&d), [true], "a finger, the mouse holds it");
    finger(&mut d, 1, TouchStep::Begin, at);
    finger(&mut d, 1, TouchStep::End, at);
    d.pump(SETTLE);
    assert_eq!(held(&d), [true], "a finger on it too");
    d.pointer_button(2, true).unwrap();
    d.pointer_button(2, false).unwrap();
    d.pump(SETTLE);
    assert_eq!(held(&d), [true], "another button");
    d.pointer_button(1, false).unwrap();
    d.pump(SETTLE);
    assert_eq!(held(&d), [true, false]);
}

fn set(d: &mut GtkTestDriver, id: WidgetId, prop: Prop) {
    d.apply_mutations(vec![Mutation::SetProp { id, prop }]);
    d.pump(SETTLE);
}

/// The app disables or hides what is pressed: one `Cancel`, whoever pressed,
/// and nothing as that lets go. The next press is one.
fn a_press_that_is_taken_away_ends_once() {
    let away = [
        (Prop::Enabled(false), Prop::Enabled(true)),
        (Prop::Hidden(true), Prop::Hidden(false)),
    ];
    for (goes, comes) in &away {
        for mouse in [false, true] {
            let mut d = boot(|| {
                let pad = Surface::new().height(100.0).on_click(|| log("click"));
                pad.on_pointer(heard("pad")).into()
            });
            let pad = find(&d, |d, id| {
                d.snapshot(id).is_some_and(|s| s.frame.height == 100.0)
            });
            let case = format!("{goes:?}, mouse: {mouse}");
            d.pointer_move(pad, 40.0, 30.0).unwrap();
            let down = |d: &mut GtkTestDriver, down: bool| match (mouse, down) {
                (true, _) => d.pointer_button(1, down).unwrap(),
                (_, true) => touch(d, TouchStep::Begin, (40.0, 30.0)),
                (_, false) => touch(d, TouchStep::End, (40.0, 30.0)),
            };
            down(&mut d, true);
            assert_eq!(logged(), ["pad Down 1"], "{case}");
            set(&mut d, pad, goes.clone());
            assert_eq!(logged(), ["pad Cancel 0"], "{case}");
            set(&mut d, pad, comes.clone());
            down(&mut d, false);
            d.pump(SETTLE);
            assert_eq!(logged(), [""; 0], "{case}");
            wait(&mut d, LONG);
            down(&mut d, true);
            down(&mut d, false);
            d.pump(SETTLE);
            assert_eq!(logged(), ["pad Down 1", "pad Up 1", "click"], "{case}");
        }
        let mut d = boot(|| CellGrid::new(&CellGridHandle::new()).into());
        let id = the_grid(&d);
        d.clear_events();
        touch(&mut d, TouchStep::Begin, (40.0, 30.0));
        set(&mut d, id, goes.clone());
        set(&mut d, id, comes.clone());
        touch(&mut d, TouchStep::End, (40.0, 30.0));
        d.pump(SETTLE);
        let heard = pointer_events(&d).into_iter().map(|(phase, _)| phase);
        let heard: Vec<_> = heard.collect();
        assert_eq!(
            heard,
            [PointerPhase::Down, PointerPhase::Cancel],
            "{goes:?}"
        );
    }
}

/// A finger on a label is for the surface beneath, and waits, as they are in
/// something that scrolls. The surface goes and comes back: that was no tap,
/// nor is it a held finger.
fn what_goes_while_a_finger_waits_gets_nothing() {
    let away = [
        (Prop::Enabled(false), Prop::Enabled(true)),
        (Prop::Hidden(true), Prop::Hidden(false)),
    ];
    for (goes, comes) in &away {
        for (at, held) in [(150.0, false), (150.0, true), (30.0, false), (30.0, true)] {
            let mut d = boot(|| {
                let pad = |name: &'static str| {
                    let pad = Surface::new().height(60.0).on_click(move || log(name));
                    pad.on_pointer(heard(name))
                };
                let up = Edges {
                    top: -60.0,
                    ..Edges::default()
                };
                let label = Text::new("Label").height(60.0).tooltip("Over");
                let column = Column::new()
                    .child(pad("plain"))
                    .child(Surface::new().height(60.0))
                    .child(pad("lettered").height(58.0))
                    .child(label.margin(up))
                    .child(Surface::new().height(900.0));
                Scroll::new(column).grow().into()
            });
            let height = if at > 60.0 { 58.0 } else { 60.0 };
            let pad = find(&d, |d, id| {
                d.snapshot(id)
                    .is_some_and(|s| (s.frame.height - height).abs() < 0.5)
            });
            let case = format!("{goes:?} at {at}, held: {held}");
            touch(&mut d, TouchStep::Begin, (40.0, at));
            assert_eq!(logged(), [""; 0], "{case}");
            for prop in [goes, comes] {
                let prop = prop.clone();
                d.apply_mutations(vec![Mutation::SetProp { id: pad, prop }]);
            }
            if held {
                wait(&mut d, LONG);
            }
            touch(&mut d, TouchStep::End, (40.0, at));
            wait(&mut d, SETTLE);
            assert_eq!(logged(), [""; 0], "{case}");
            wait(&mut d, LONG);
            tap(&mut d, (40.0, at));
            assert_eq!(logged().len(), 3, "the next, {case}");
        }
    }
}

/// So for what GTK keeps sensitive though it is disabled (a calendar's day,
/// for the arrow keys), and for what takes no clicks any more.
fn what_takes_no_more_presses_gets_none() {
    let disabled = vec![Prop::Enabled(false), Prop::Enabled(true)];
    for goes in [disabled, vec![Prop::Clickable(false)]] {
        for held in [false, true] {
            let mut d = boot(|| {
                let day = Surface::new().height(60.0).on_click(|| log("day"));
                let day = day.focusable(true).a11y_role(AccessibilityRole::Cell);
                let column = Column::new().child(day);
                let column = column.child(Surface::new().height(900.0));
                Scroll::new(column).grow().into()
            });
            let id = of_height(&d, 60.0);
            tap(&mut d, (40.0, 30.0));
            assert_eq!(logged(), ["day"]);
            wait(&mut d, LONG);
            touch(&mut d, TouchStep::Begin, (40.0, 30.0));
            for prop in goes.clone() {
                d.apply_mutations(vec![Mutation::SetProp { id, prop }]);
            }
            if held {
                wait(&mut d, LONG);
            }
            touch(&mut d, TouchStep::End, (40.0, 30.0));
            d.pump(SETTLE);
            assert_eq!(logged(), [""; 0], "{goes:?}, held: {held}");
        }
    }
}

/// Nothing scrolls, so a finger that goes down the grid selects. Once it has
/// more lines than it shows, that scrolls them.
fn a_grid_with_nothing_to_scroll_selects() {
    let grid = CellGridHandle::new();
    let shown = grid.clone();
    let mut d = boot(move || {
        let (columns, rows) = (30, 10);
        let view = CellGrid::new(&shown).size(GridSize::Fixed { columns, rows });
        view.history(History::Lines(100)).into()
    });
    let id = the_grid(&d);
    grid.update(|frame| {
        for row in 0..8 {
            frame.put(row, 0, &format!("line {row:02}"), CellStyle::new());
        }
    });
    d.flush();
    d.pump(SETTLE);
    d.clear_events();
    pan(&mut d, (20.0, 20.0), (20.0, 100.0));
    let heard: Vec<_> = pointer_events(&d).into_iter().map(|(p, _)| p).collect();
    assert_eq!(heard.first(), Some(&PointerPhase::Down));
    assert_eq!(heard.last(), Some(&PointerPhase::Up), "{heard:?}");
    let selected = grid.selected_text().unwrap_or_default();
    assert!(selected.contains("line 02"), "{selected:?}");
    let rows = grid.size().rows;
    grid.update(|frame| {
        for line in 0..60 {
            frame.put(rows - 1, 0, &format!("line {line:02}"), CellStyle::new());
            frame.scroll(0..rows, 1);
        }
    });
    d.flush();
    d.pump(SETTLE);
    let top = |d: &GtkTestDriver| d.cells(id).expect("a grid").top_line;
    let end = top(&d);
    d.clear_events();
    pan(&mut d, (40.0, 30.0), (40.0, 130.0));
    assert_eq!(pointer_events(&d), []);
    assert!(top(&d) + 2 < end, "it scrolled");
}

/// Nor does such a grid keep the wheel, or a finger that goes down it, from
/// what it is in.
fn a_grid_with_nothing_to_scroll_is_in_a_scroller() {
    let mut d = boot(|| {
        let grid = CellGrid::new(&CellGridHandle::new()).height(200.0);
        let below = Text::new("below");
        let column = Column::new().child(grid).child(below);
        let column = column.child(Surface::new().height(900.0));
        Scroll::new(column).grow().into()
    });
    let below = text(&d, "below");
    let at = middle(&d, below);
    d.clear_events();
    d.wheel(W, (40.0, 60.0), false, 2).unwrap();
    wait(&mut d, LONG);
    let turned = middle(&d, below);
    assert!(turned.1 < at.1 - 20.0, "the wheel: {at:?} {turned:?}");
    d.wheel(W, (40.0, 60.0), true, 4).unwrap();
    wait(&mut d, LONG);
    assert_eq!(middle(&d, below), at);
    pan(&mut d, (40.0, 150.0), (40.0, 50.0));
    let panned = middle(&d, below);
    assert!(panned.1 < at.1 - 60.0, "a finger: {at:?} {panned:?}");
    assert_eq!(pointer_events(&d), []);
}

/// A finger that moves across what takes no drags is not held still, however
/// long it stays.
fn a_finger_that_moves_is_not_held() {
    let mut d = slider_in_a_scroll();
    touch(&mut d, TouchStep::Begin, (40.0, 90.0));
    for i in 1..=40 {
        touch(&mut d, TouchStep::Move, (40.0 + 3.0 * i as f32, 90.0));
        wait(&mut d, Duration::from_millis(20));
    }
    wait(&mut d, LONG);
    assert_eq!(logged(), [""; 0]);
    touch(&mut d, TouchStep::End, (160.0, 90.0));
    d.pump(SETTLE);
    assert_eq!(logged(), ["card Down 1", "card Up 1"], "as it lifts");
}

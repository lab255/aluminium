//! A dialog that comes in the middle of something the user does: the rest of
//! it does not reach what is behind the dialog.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aluminium_core::components::content::{
    Activation, BuildRows, Cell as TableCell, List, ListRow, Table, TableColumn, TableColumnWidth,
    TableLayout,
};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Event, Mutation, PointerEvent, PointerMask, PointerPhase, Prop};
use aluminium_core::view::{show_modal_overlay, OverlayHandle, OverlayPlacement};
use aluminium_core::{WidgetId, WidgetKind, WindowId};
use aluminium_macos::MacosTestDriver;
use objc2::rc::Retained;
use objc2::{define_class, msg_send, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSButton, NSColor, NSColorPanel, NSEvent, NSEventMask, NSEventModifierFlags,
    NSEventType, NSStepper, NSTableHeaderView, NSTableView, NSView, NSWindow,
};
use objc2_foundation::{ns_string, NSDate, NSDefaultRunLoopMode, NSPoint, NSRunLoop};

use super::behind::inside;
use super::common::{driver, hold_button, make_key, only, wait_for, SETTLE};
use super::focus::{key_down, press, PLAIN};

pub const TESTS: &[(&str, fn())] = &[
    (
        "behind_again::a_step_after_the_number_it_took",
        a_step_after_the_number_it_took,
    ),
    (
        "behind_again::a_click_that_selects_does_not_activate_too",
        a_click_that_selects_does_not_activate_too,
    ),
    (
        "behind_again::a_click_that_takes_a_number_does_not_select_too",
        a_click_that_takes_a_number_does_not_select_too,
    ),
    (
        "behind_again::a_press_ends_with_cancel",
        a_press_ends_with_cancel,
    ),
    (
        "behind_again::a_dialog_the_cancel_closes_ends_the_press",
        a_dialog_the_cancel_closes_ends_the_press,
    ),
    (
        "behind_again::a_press_that_hides_its_surface_is_over",
        a_press_that_hides_its_surface_is_over,
    ),
    (
        "behind_again::a_press_is_forgotten_with_the_key_window",
        a_press_is_forgotten_with_the_key_window,
    ),
    (
        "behind_again::a_press_from_before_clicks_nothing_after",
        a_press_from_before_clicks_nothing_after,
    ),
    (
        "behind_again::a_drag_over_cells_ends",
        a_drag_over_cells_ends,
    ),
    (
        "behind_again::a_held_key_is_one_press",
        a_held_key_is_one_press,
    ),
    ("behind_again::a_columns_edge_stays", a_columns_edge_stays),
    (
        "behind_again::a_drag_is_over_when_the_dialog_goes_too",
        a_drag_is_over_when_the_dialog_goes_too,
    ),
    (
        "behind_again::a_press_on_cells_that_takes_a_number_is_none",
        a_press_on_cells_that_takes_a_number_is_none,
    ),
    (
        "behind_again::a_press_on_the_toolbar_is_over_too",
        a_press_on_the_toolbar_is_over_too,
    ),
    (
        "behind_again::a_drag_over_cells_that_is_over_scrolls_nothing",
        a_drag_over_cells_that_is_over_scrolls_nothing,
    ),
    ("behind_again::a_slider_stays", a_slider_stays),
    ("behind_again::a_colour_stays", a_colour_stays),
    (
        "behind_again::a_colour_waits_for_its_own_drag",
        a_colour_waits_for_its_own_drag,
    ),
    ("behind_again::a_divider_stays", a_divider_stays),
];

const MAIN: WindowId = WindowId(1);

thread_local! {
    /// No dialog is to come.
    static QUIET: Cell<bool> = const { Cell::new(false) };
    /// What has a dialog come (`a_press_on_the_toolbar_is_over_too`).
    static OPEN: RefCell<Option<Retained<NSButton>>> = const { RefCell::new(None) };
    /// The window loses the keyboard in the middle of a drag.
    static LOSES: Cell<bool> = const { Cell::new(false) };
    /// [`flash`] showed its dialog, and it has gone.
    static FLASHED: Cell<bool> = const { Cell::new(false) };
    static NOTICE: RefCell<Option<OverlayHandle>> = const { RefCell::new(None) };
}

/// Open a dialog with nothing in it, once.
fn notice() {
    if !QUIET.get() && NOTICE.with(|n| n.borrow().is_none()) {
        let shown = show_modal_overlay(OverlayPlacement::Center, || Text::new("Notice").into());
        NOTICE.set(Some(shown));
    }
}

/// [`notice`] with a field that closes it as it gets the focus: come and gone
/// before the event that is being told is over.
fn flash() {
    if QUIET.replace(true) {
        return;
    }
    let gone = |has: bool| {
        if let Some(shown) = NOTICE.take().filter(|_| has) {
            shown.close();
            FLASHED.set(true);
        }
    };
    let content = move || TextInput::new().autofocus().on_focus(gone).into();
    let shown = show_modal_overlay(OverlayPlacement::Center, content);
    NOTICE.set(Some(shown));
}

/// The dialog has come, and is there still if it was not a flash. Nothing
/// more comes.
fn came(driver: &mut MacosTestDriver, flashes: bool) {
    assert_eq!((FLASHED.get(), shown()), (flashes, !flashes), "the dialog");
    if !flashes {
        close(driver);
    }
    QUIET.set(true);
}

/// Has a dialog come, for a moment or to stay.
fn come(flashes: bool) {
    if flashes {
        flash();
    } else {
        notice();
    }
}

fn shown() -> bool {
    NOTICE.with(|n| n.borrow().is_some())
}

fn close(driver: &mut MacosTestDriver) {
    let handle = driver.core().handle();
    let close = || NOTICE.take().expect("a dialog").close();
    handle.run_on_ui(close).expect("it closes");

    driver.pump(SETTLE);
}

fn boot(content: impl Fn() -> View + 'static) -> (MacosTestDriver, Retained<NSWindow>) {
    NOTICE.take();
    QUIET.set(false);
    FLASHED.set(false);
    let window = Window::new("Behind", content).size(500.0, 400.0);
    let mut driver = driver(App::new().window(window));
    let window = make_key(&mut driver, MAIN);
    (driver, window)
}

type Heard<T> = Rc<RefCell<Vec<T>>>;

/// The middle of widget `id`, in its window.
fn middle(driver: &MacosTestDriver, id: WidgetId) -> (f32, f32) {
    let view = driver.view(id).expect("its view");
    let frame = view.convertRect_toView(view.bounds(), None);
    let height = view
        .window()
        .unwrap()
        .contentView()
        .unwrap()
        .bounds()
        .size
        .height;
    let y = height - frame.origin.y - frame.size.height / 2.0;
    ((frame.origin.x + frame.size.width / 2.0) as f32, y as f32)
}

/// A drag AppKit follows itself, from its first event to its last: from
/// `from` of `view` to each of `to`, where it ends.
fn drag(driver: &mut MacosTestDriver, view: &NSView, from: NSPoint, to: &[NSPoint]) {
    let window = view.window().expect("its window");
    let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
    let number = window.windowNumber();
    let event = |kind, at: NSPoint| mouse(kind, view.convertPoint_toView(at, None), number);
    for at in to {
        app.postEvent_atStart(&event(NSEventType::LeftMouseDragged, *at), false);
    }
    app.postEvent_atStart(&event(NSEventType::LeftMouseUp, *to.last().unwrap()), false);
    app.sendEvent(&event(NSEventType::LeftMouseDown, from));
    driver.pump(SETTLE);
}

/// As [`drag`], but the pointer rests after the first of `to`, and the dialog
/// that came goes meanwhile. The button counts as held all the while, which
/// macOS 15's slider asks: else its drag would be over with no dialog too.
fn drag_with_a_rest(driver: &mut MacosTestDriver, view: &NSView, from: NSPoint, to: &[NSPoint]) {
    let _held = hold_button();
    let number = view.window().expect("its window").windowNumber();
    let at = |point| view.convertPoint_toView(point, None);
    let handle = driver.core().handle();
    let rest = std::time::Duration::from_millis(200);
    let mut steps: Vec<_> = to
        .iter()
        .map(|to| (NSEventType::LeftMouseDragged, at(*to)))
        .collect();
    steps.push((NSEventType::LeftMouseUp, at(*to.last().unwrap())));
    let first = steps.remove(0);
    let others = std::thread::spawn(move || {
        std::thread::sleep(rest);
        let went = handle.run_on_ui(|| {
            if let Some(shown) = NOTICE.take() {
                shown.close();
                QUIET.set(true);
            }
            let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
            if let Some(window) = app.keyWindow().filter(|_| LOSES.get()) {
                window.resignKeyWindow();
            }
        });
        went.expect("the app runs");
        for (kind, at) in steps {
            std::thread::sleep(rest);
            let step = move || {
                let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
                app.postEvent_atStart(&mouse(kind, at, number), false);
            };
            handle.run_on_ui(step).expect("the app runs");
        }
    });
    let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
    app.postEvent_atStart(&mouse(first.0, first.1, number), false);
    app.sendEvent(&mouse(NSEventType::LeftMouseDown, at(from), number));
    others.join().unwrap();
    driver.pump(SETTLE);
}

/// An event of the primary button, in the coordinates of window `number`.
fn mouse(kind: NSEventType, at: NSPoint, number: isize) -> Retained<NSEvent> {
    NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        kind,
        at,
        NSEventModifierFlags::empty(),
        0.0,
        number,
        None,
        0,
        1,
        1.0,
    )
    .expect("a mouse event")
}

/// "7" typed over a 1, then a click on the stepper: whichever of the two the
/// app hears of has a dialog come, and it hears of no other.
fn a_step_after_the_number_it_took() {
    for flashes in [false, true] {
        let heard: Heard<f64> = Rc::default();
        let hears = heard.clone();
        let (mut driver, window) = boot(move || {
            let hears = hears.clone();
            let field = NumberInput::new(0.0, 100.0).value(|| 1.0).step(1.0);
            let field = field.on_change(move |v| {
                hears.borrow_mut().push(v);
                come(flashes);
            });
            field.into()
        });
        let id = only(&driver, WidgetKind::NumberInput);
        let view = driver.input_view(id).expect("its view");
        window.makeFirstResponder(Some(&view));
        driver.pump(SETTLE);
        press(&mut driver, &window, "7", 26, PLAIN);
        let whole = driver.view(id).expect("its view");
        let stepper = inside::<NSStepper>(&whole).expect("its stepper");
        super::common::click_native(&mut driver, &stepper);
        driver.pump(SETTLE);
        assert_eq!(heard.borrow().len(), 1, "flashes: {flashes}");
        came(&mut driver, flashes);
    }
}

/// A colour that is dragged in the panel has a dialog come: the rest of that
/// drag is not heard of, nor a final colour. Another press is another drag,
/// also when neither it nor the release before it changed the colour.
fn a_colour_stays() {
    use aluminium_core::protocol::{ColorUpdate, Rgba};
    for flashes in [false, true] {
        let heard: Heard<Rgba> = Rc::default();
        let hears = heard.clone();
        let (mut driver, _) = boot(move || {
            let hears = hears.clone();
            let color = signal(Rgba::rgb(1, 2, 3));
            let well = ColorPicker::new(color).update(ColorUpdate::Live);
            let well = well.on_change(move |c| {
                hears.borrow_mut().push(c);
                come(flashes);
            });
            let open = Button::new("Open").on_click(move || come(flashes));
            Column::new().child(well).child(open).into()
        });
        let id = only(&driver, WidgetKind::ColorWell);
        let open = only(&driver, WidgetKind::Button);
        let choose = |driver: &mut MacosTestDriver, red, committed| {
            let color = Rgba::rgb(red, 2, 3);
            driver.perform(id, NativeAction::SetColor { color, committed });
            driver.run_for(SETTLE);
        };
        choose(&mut driver, 10, false);
        assert_eq!(*heard.borrow(), [Rgba::rgb(10, 2, 3)]);
        choose(&mut driver, 20, false);
        choose(&mut driver, 30, true);
        assert_eq!(heard.borrow().len(), 1, "flashes: {flashes}");
        came(&mut driver, flashes);
        choose(&mut driver, 40, true);
        let last = heard.borrow().last().copied();
        assert_eq!(last, Some(Rgba::rgb(40, 2, 3)), "flashes: {flashes}");
        let again = || {
            QUIET.set(false);
            FLASHED.set(false);
            heard.borrow_mut().clear();
        };
        let red = |red| Rgba::rgb(red, 2, 3);
        // Let go where it is, and pressed there again.
        again();
        choose(&mut driver, 50, false);
        choose(&mut driver, 60, false);
        assert_eq!(*heard.borrow(), [red(50)], "flashes: {flashes}");
        came(&mut driver, flashes);
        driver.press_color_panel(id, false);
        driver.press_color_panel(id, true);
        choose(&mut driver, 70, false);
        assert_eq!(heard.borrow().last(), Some(&red(70)), "flashes: {flashes}");
        choose(&mut driver, 80, true);
        assert_eq!(heard.borrow().last(), Some(&red(80)), "flashes: {flashes}");
        // Pressed, but not moved yet as the dialog comes.
        again();
        driver.press_color_panel(id, true);
        driver.perform(open, NativeAction::Click);
        driver.run_for(SETTLE);
        came(&mut driver, flashes);
        choose(&mut driver, 90, false);
        assert!(heard.borrow().is_empty(), "{flashes}: {:?}", heard.borrow());
        driver.press_color_panel(id, false);
        driver.run_for(SETTLE);
        assert!(heard.borrow().is_empty(), "{flashes}: {:?}", heard.borrow());
        // A colour by other means than the pointer is no part of that drag.
        let panel = NSColorPanel::sharedColorPanel(MainThreadMarker::new().unwrap());
        let (r, g, b) = (100.0 / 255.0, 2.0 / 255.0, 3.0 / 255.0);
        panel.setColor(&NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 1.0));
        driver.run_for(SETTLE);
        assert_eq!(heard.borrow().last(), Some(&red(100)), "flashes: {flashes}");
    }
}

/// A drag in the colour panel is over, and the app is busy: events wait as it
/// looks whether the button is up. The last of that drag give no colour. But
/// those of a third drag do not keep the second from its colour.
fn a_colour_waits_for_its_own_drag() {
    use aluminium_core::protocol::{ColorUpdate, Rgba};
    let heard: Heard<Rgba> = Rc::default();
    let hears = heard.clone();
    let (mut driver, window) = boot(move || {
        let hears = hears.clone();
        let well = ColorPicker::new(signal(Rgba::rgb(1, 2, 3))).update(ColorUpdate::OnCommit);
        let well = well.on_change(move |c| hears.borrow_mut().push(c));
        let open = Button::new("Open").on_click(flash);
        Column::new().child(well).child(open).into()
    });
    let id = only(&driver, WidgetKind::ColorWell);
    let open = only(&driver, WidgetKind::Button);
    let red = |red| Rgba::rgb(red, 2, 3);
    let choose = |driver: &mut MacosTestDriver, color, committed| {
        driver.perform(id, NativeAction::SetColor { color, committed });
    };
    let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
    // In our window, below what is in it. AppKit makes a session for the menu
    // bar with every app's main menu. On macOS 26 that one looks at each event
    // the app takes from the queue, and a press of no window opens the menu bar
    // for it: the app then waits in the menu's loop for ever.
    let (nothing, number) = (NSPoint::new(250.0, 40.0), window.windowNumber());
    let post = |kind| app.postEvent_atStart(&mouse(kind, nothing, number), false);
    // The app's next event of a kind becomes its current one, and nothing else
    // has its turn.
    let next = |kind: NSEventType| {
        let event = app.nextEventMatchingMask_untilDate_inMode_dequeue(
            NSEventMask(1 << kind.0),
            Some(&NSDate::distantPast()),
            ns_string!("AluminiumTestPoll"),
            true,
        );
        assert_eq!(event.expect("an event").r#type(), kind);
    };
    // The timers have their turn, and no event.
    let timers = || {
        let until = std::time::Instant::now() + std::time::Duration::from_millis(200);
        while std::time::Instant::now() < until {
            let slice = NSDate::dateWithTimeIntervalSinceNow(0.02);
            // SAFETY: Foundation's constant.
            NSRunLoop::currentRunLoop().runMode_beforeDate(unsafe { NSDefaultRunLoopMode }, &slice);
        }
    };
    choose(&mut driver, red(10), true);
    driver.run_for(SETTLE);
    assert_eq!(heard.take(), [red(10)]);

    // The first drag's last events still wait.
    driver.press_color_panel(id, true);
    driver.perform(open, NativeAction::Click);
    assert!(FLASHED.get(), "no dialog");
    driver.press_color_panel(id, false);
    next(NSEventType::LeftMouseUp);
    post(NSEventType::MouseMoved);
    next(NSEventType::MouseMoved);
    post(NSEventType::LeftMouseDragged);
    post(NSEventType::LeftMouseUp);
    timers();
    next(NSEventType::LeftMouseDragged);
    let panel = NSColorPanel::sharedColorPanel(MainThreadMarker::new().unwrap());
    let (r, g, b) = (20.0 / 255.0, 2.0 / 255.0, 3.0 / 255.0);
    panel.setColor(&NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 1.0));
    next(NSEventType::LeftMouseUp);
    driver.run_for(SETTLE);
    assert!(heard.borrow().is_empty(), "{:?}", heard.borrow());

    // A second drag, right after one that is over, and a third that waits.
    QUIET.set(false);
    FLASHED.set(false);
    driver.press_color_panel(id, true);
    driver.perform(open, NativeAction::Click);
    assert!(FLASHED.get(), "no dialog");
    driver.press_color_panel(id, false);
    next(NSEventType::LeftMouseUp);
    driver.press_color_panel(id, true);
    choose(&mut driver, red(30), false);
    driver.press_color_panel(id, false);
    next(NSEventType::LeftMouseUp);
    assert!(heard.borrow().is_empty(), "{:?}", heard.borrow());
    post(NSEventType::LeftMouseDown);
    post(NSEventType::LeftMouseDragged);
    post(NSEventType::LeftMouseUp);
    timers();
    assert_eq!(*heard.borrow(), [red(30)]);
    driver.run_for(SETTLE);
    assert_eq!(*heard.borrow(), [red(30)]);
}

/// One click selects a row and activates it: never with a dialog there, which
/// the selection has come. What activated is told whether it was.
fn a_click_that_selects_does_not_activate_too() {
    for (composed, flashes) in [(true, false), (false, false), (true, true), (false, true)] {
        let selected = signal(None::<u32>);
        let opened: Heard<bool> = Rc::default();
        let opens = opened.clone();
        let (mut driver, _) = boot(move || {
            effect(move || {
                if selected.get().is_some() {
                    come(flashes);
                }
            });
            let opens = opens.clone();
            let activated = move |_: Vec<u32>| {
                opens.borrow_mut().push(shown());
            };
            if composed {
                let row = |i: &u32| ListRow::new(format!("Row {i}"));
                let list = List::new(|| (0..5u32).collect(), |i: &u32| *i, row);
                let list = list
                    .build_rows(BuildRows::All)
                    .selection(selected)
                    .on_activate(activated);
                list.activation(Activation::SingleClick).into()
            } else {
                let cell = |i: &u32| TableCell::text(format!("Row {i}"));
                let table = Table::new(|| (0..5u32).collect(), |i: &u32| *i);
                let table = table
                    .label("Rows")
                    .column(TableColumn::new("name", "Name", cell));
                let table = table.selection(selected).on_activate(activated);
                table.activation(Activation::SingleClick).into()
            }
        });
        let all = driver.widget_ids();
        let kind = |id| driver.snapshot(id).map(|s| s.kind);
        let table = all
            .into_iter()
            .find(|id| kind(*id) == Some(WidgetKind::Table));
        let at = match table {
            Some(id) => row(&driver, id, 2),
            None => middle(&driver, super::common::find_text(&driver, "Row 2")),
        };
        click(&mut driver, at);
        assert_eq!(selected.get_untracked(), Some(2));
        let case = format!("composed: {composed}, flashes: {flashes}");
        assert!(opened.borrow().is_empty(), "{case}");
        // Another click, once it has closed, does both.
        came(&mut driver, flashes);
        click(&mut driver, (at.0, at.1 + 30.0));
        assert_ne!(selected.get_untracked(), Some(2));
        assert_eq!(opened.borrow().len(), 1, "{case}");
    }
}

/// The middle of row `n` of table `id`, in its window.
fn row(driver: &MacosTestDriver, id: WidgetId, n: isize) -> (f32, f32) {
    let view = table_view(driver, id);
    let row = view.convertRect_toView(view.rectOfRow(n), None);
    let height = view
        .window()
        .unwrap()
        .contentView()
        .unwrap()
        .bounds()
        .size
        .height;
    let y = height - row.origin.y - row.size.height / 2.0;
    (row.origin.x as f32 + 60.0, y as f32)
}

fn click(driver: &mut MacosTestDriver, (x, y): (f32, f32)) {
    let primary = PointerButton::Primary;
    driver.pointer_down(MAIN, x, y, primary).unwrap();
    driver.pump(SETTLE);
    driver.pointer_up(MAIN, x, y, primary).unwrap();
    driver.pump(SETTLE);
}

fn table_view(driver: &MacosTestDriver, id: WidgetId) -> Retained<NSTableView> {
    inside::<NSTableView>(&driver.view(id).expect("its view")).expect("an NSTableView")
}

/// A number is typed, and a table's row clicked: the table takes the focus,
/// and so the field its number, which has a dialog come. Nothing is selected
/// until a click after it has closed.
fn a_click_that_takes_a_number_does_not_select_too() {
    for flashes in [false, true] {
        let selected = signal(None::<u32>);
        let heard: Heard<f64> = Rc::default();
        let hears = heard.clone();
        let (mut driver, window) = boot(move || {
            let hears = hears.clone();
            let field = NumberInput::new(0.0, 100.0).value(|| 1.0);
            let field = field.on_change(move |v| {
                hears.borrow_mut().push(v);
                come(flashes);
            });
            let cell = |i: &u32| TableCell::text(format!("Row {i}"));
            let table = Table::new(|| (0..5u32).collect(), |i: &u32| *i).label("Rows");
            let table = table.column(TableColumn::new("name", "Name", cell));
            Column::new()
                .child(field)
                .child(table.selection(selected))
                .into()
        });
        let field = only(&driver, WidgetKind::NumberInput);
        let at = row(&driver, only(&driver, WidgetKind::Table), 2);
        let view = driver.input_view(field).expect("its view");
        window.makeFirstResponder(Some(&view));
        driver.pump(SETTLE);
        press(&mut driver, &window, "7", 26, PLAIN);
        click(&mut driver, at);
        assert_eq!(*heard.borrow(), [7.0]);
        assert_eq!(selected.get_untracked(), None);
        came(&mut driver, flashes);
        click(&mut driver, at);
        assert_eq!(selected.get_untracked(), Some(2));
    }
}

/// A surface that is pressed, or dragged, has a dialog come: that ends what
/// the user does to it, where it was last heard of.
fn a_press_ends_with_cancel() {
    use PointerPhase::{Cancel, Down, Move, Up};
    let steps = [Down, Move, Up];
    let cases = steps.into_iter().flat_map(|on| [(on, false), (on, true)]);
    for (on, flashes) in cases {
        let heard: Heard<(PointerPhase, f32)> = Rc::default();
        let clicks = Rc::new(Cell::new(0));
        let (hears, clicked) = (heard.clone(), clicks.clone());
        let (mut driver, _) = boot(move || {
            let (hears, clicked) = (hears.clone(), clicked.clone());
            let pad = Surface::new().width(200.0).height(40.0);
            let pad = pad.on_click(move || clicked.set(clicked.get() + 1));
            let mask = PointerMask::PRESS | PointerMask::DRAG;
            let pad = pad.on_pointer_events(mask, move |e: PointerEvent| {
                hears.borrow_mut().push((e.phase, e.x));
                if e.phase == on {
                    come(flashes);
                }
            });
            Column::new().child(pad).into()
        });
        let id = only(&driver, WidgetKind::Surface);
        let (x, y) = middle(&driver, id);
        driver
            .pointer_down(MAIN, x, y, PointerButton::Primary)
            .unwrap();
        for by in [10.0, 20.0] {
            driver.pointer_move(MAIN, x + by, y).unwrap();
        }
        driver
            .pointer_up(MAIN, x + 20.0, y, PointerButton::Primary)
            .unwrap();
        driver.pump(SETTLE);
        let expected = match on {
            Down => vec![(Down, 100.0), (Cancel, 100.0)],
            Move => vec![(Down, 100.0), (Move, 110.0), (Cancel, 110.0)],
            _ => vec![(Down, 100.0), (Move, 110.0), (Move, 120.0), (Up, 120.0)],
        };
        assert_eq!(*heard.borrow(), expected, "on {on:?}, flashes: {flashes}");
        assert_eq!(clicks.get(), 0, "clicked, on {on:?}, flashes: {flashes}");
        came(&mut driver, flashes);
        driver
            .pointer_down(MAIN, x, y, PointerButton::Primary)
            .unwrap();
        driver
            .pointer_up(MAIN, x, y, PointerButton::Primary)
            .unwrap();
        assert_eq!(clicks.get(), 1);
    }
}

/// A surface's press has a dialog come, and the end of that press has it go:
/// the release is not a click.
fn a_dialog_the_cancel_closes_ends_the_press() {
    let heard: Heard<PointerPhase> = Rc::default();
    let clicks = Rc::new(Cell::new(0));
    let (hears, clicked) = (heard.clone(), clicks.clone());
    let (mut driver, _) = boot(move || {
        let (hears, clicked) = (hears.clone(), clicked.clone());
        let pad = Surface::new().width(200.0).height(40.0);
        let pad = pad.on_click(move || clicked.set(clicked.get() + 1));
        let mask = PointerMask::PRESS | PointerMask::DRAG;
        let pad = pad.on_pointer_events(mask, move |e: PointerEvent| {
            hears.borrow_mut().push(e.phase);
            match e.phase {
                PointerPhase::Down => notice(),
                PointerPhase::Cancel => {
                    NOTICE.take().expect("a dialog").close();
                    QUIET.set(true);
                }
                _ => {}
            }
        });
        Column::new().child(pad).into()
    });
    let at = middle(&driver, only(&driver, WidgetKind::Surface));
    click(&mut driver, at);
    assert_eq!(*heard.borrow(), [PointerPhase::Down, PointerPhase::Cancel]);
    assert_eq!(clicks.get(), 0);
    click(&mut driver, at);
    assert_eq!(clicks.get(), 1);
}

/// A surface that its own press hides, and the end of that press shows
/// again: the press is over, no dialog needed.
fn a_press_that_hides_its_surface_is_over() {
    let clicks = Rc::new(Cell::new(0));
    let clicked = clicks.clone();
    let (mut driver, _) = boot(move || {
        let clicked = clicked.clone();
        let hidden = signal(false);
        let pad = Surface::new().width(200.0).height(40.0);
        let pad = pad.on_click(move || clicked.set(clicked.get() + 1));
        let pad = pad.on_pointer_events(PointerMask::PRESS, move |e: PointerEvent| match e.phase {
            PointerPhase::Down if !QUIET.replace(true) => hidden.set(true),
            PointerPhase::Cancel => hidden.set(false),
            _ => {}
        });
        Column::new().child(pad.hidden(move || hidden.get())).into()
    });
    let at = middle(&driver, only(&driver, WidgetKind::Surface));
    click(&mut driver, at);
    assert_eq!(clicks.get(), 0);
    click(&mut driver, at);
    assert_eq!(clicks.get(), 1);
}

/// A press that a dialog ended, and whose release never comes as the window
/// lost the keyboard, is no part of the next one.
fn a_press_is_forgotten_with_the_key_window() {
    let clicks = Rc::new(Cell::new(0));
    let clicked = clicks.clone();
    let (mut driver, window) = boot(move || {
        let clicked = clicked.clone();
        let pad = Surface::new().width(200.0).height(40.0);
        let pad = pad.on_click(move || clicked.set(clicked.get() + 1));
        let open = Button::new("Open").on_click(notice);
        Column::new().child(open).child(pad).into()
    });
    let at = middle(&driver, only(&driver, WidgetKind::Surface));
    let primary = PointerButton::Primary;
    driver.pointer_down(MAIN, at.0, at.1, primary).unwrap();
    driver.perform(only(&driver, WidgetKind::Button), NativeAction::Click);
    driver.pump(SETTLE);
    close(&mut driver);
    assert_eq!(driver.presses_held(), 1);
    window.resignKeyWindow();
    driver.pump(SETTLE);
    assert_eq!(driver.presses_held(), 0);
    // Should the release come after all, it is none.
    driver.pointer_up(MAIN, at.0, at.1, primary).unwrap();
    assert_eq!(clicks.get(), 0);
    window.becomeKeyWindow();
    click(&mut driver, at);
    assert_eq!(clicks.get(), 1);
}

/// A dialog comes by itself and goes while the button is held on something
/// clickable: the release is not a click.
fn a_press_from_before_clicks_nothing_after() {
    let clicks = Rc::new(Cell::new(0));
    let clicked = clicks.clone();
    let (mut driver, _) = boot(move || {
        let clicked = clicked.clone();
        let pad = Surface::new().width(200.0).height(40.0);
        let pad = pad.on_click(move || clicked.set(clicked.get() + 1));
        let open = Button::new("Open").on_click(notice);
        Column::new().child(open).child(pad).into()
    });
    let at = middle(&driver, only(&driver, WidgetKind::Surface));
    let primary = PointerButton::Primary;
    driver.pointer_down(MAIN, at.0, at.1, primary).unwrap();
    driver.perform(only(&driver, WidgetKind::Button), NativeAction::Click);
    driver.pump(SETTLE);
    assert!(shown(), "no dialog");
    close(&mut driver);
    driver.pointer_up(MAIN, at.0, at.1, primary).unwrap();
    driver.pump(SETTLE);
    assert_eq!(clicks.get(), 0);
    click(&mut driver, at);
    assert_eq!(clicks.get(), 1);
}

/// Any end the system or the app puts to a press on a cell grid is a `Cancel`,
/// and its program hears a release, once: it would stay in its drag. Another
/// button that comes and goes meanwhile is no part of it.
fn a_drag_over_cells_ends() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum By {
        Dialog,
        Flash,
        KeyLost,
        Disabled,
        Hidden,
        OtherButton,
    }
    use By::*;
    use PointerPhase::{Cancel, Down, Move, Up};
    for by in [Dialog, Flash, KeyLost, Disabled, Hidden, OtherButton] {
        let heard: Heard<String> = Rc::default();
        let hears = heard.clone();
        let (mut driver, window) = boot(move || {
            let hears = hears.clone();
            let hidden = signal(false);
            let size = GridSize::Fixed {
                columns: 20,
                rows: 4,
            };
            let grid = CellGrid::new(&CellGridHandle::new()).size(size);
            let grid = grid.mouse(CellMouse::Report).on_input(move |input| {
                if let CellInput::Pointer(p) = input {
                    hears.borrow_mut().push(format!("{:?}", p.action));
                    match by {
                        Dialog | Flash => come(by == Flash),
                        Hidden => hidden.set(!QUIET.replace(true)),
                        _ => {}
                    }
                }
            });
            Column::new()
                .child(grid)
                .hidden(move || hidden.get())
                .into()
        });
        let id = only(&driver, WidgetKind::CellGrid);
        let enable = |driver: &mut MacosTestDriver, on: bool| {
            let prop = Prop::Enabled(on);
            driver.apply(vec![Mutation::SetProp { id, prop }]);
        };
        driver.record_cells_events(id).unwrap();
        let (x, y) = middle(&driver, id);
        let primary = PointerButton::Primary;
        let first = Some(primary);
        driver.pointer_down(MAIN, x, y, primary).unwrap();
        driver.pump(SETTLE);
        match by {
            Dialog | Flash | Hidden => {}
            KeyLost => window.resignKeyWindow(),
            Disabled => enable(&mut driver, false),
            OtherButton => {
                let other = PointerButton::Middle;
                driver.pointer_down(MAIN, x, y, other).unwrap();
                driver.pointer_up(MAIN, x, y, other).unwrap();
            }
        }
        driver.pump(SETTLE);
        driver.pointer_move(MAIN, x + 60.0, y).unwrap();
        driver.pointer_up(MAIN, x + 60.0, y, primary).unwrap();
        driver.pump(SETTLE);
        let phases = |driver: &mut MacosTestDriver| -> Vec<_> {
            let of = |e| match e {
                Event::Pointer(p) => Some((p.phase, p.button, p.click_count)),
                _ => None,
            };
            let events = driver.take_cells_events(id).unwrap();
            events.into_iter().filter_map(of).collect()
        };
        let (told, told_app) = match by {
            OtherButton => (
                vec![(Down, first, 1), (Move, first, 0), (Up, first, 1)],
                vec![
                    "Press(Primary)",
                    "Move { held: Some(Primary) }",
                    "Release(Primary)",
                ],
            ),
            _ => (
                vec![(Down, first, 1), (Cancel, first, 0)],
                vec!["Press(Primary)", "Release(Primary)"],
            ),
        };
        assert_eq!(phases(&mut driver), told, "{by:?}");
        assert_eq!(*heard.borrow(), told_app, "{by:?}");
        // The next press is one of its own.
        if matches!(by, Dialog | Flash) {
            came(&mut driver, by == Flash);
        }
        enable(&mut driver, true);
        if by == KeyLost {
            window.becomeKeyWindow();
        }
        driver.pump(SETTLE);
        click(&mut driver, (x, y));
        let next = phases(&mut driver).into_iter().map(|told| (told.0, told.1));
        let next: Vec<_> = next.collect();
        assert_eq!(next, [(Down, first), (Up, first)], "{by:?}");
    }
}

/// A key is held in a field whose answer to it has a dialog come and go: its
/// repeats do nothing more there, nor to the window's default button. On
/// another control they start afresh, and so does another press.
fn a_held_key_is_one_press() {
    let heard: Heard<&'static str> = Rc::default();
    let hears = heard.clone();
    let (mut driver, window) = boot(move || {
        let hears = |what| {
            let hears = hears.clone();
            move || hears.borrow_mut().push(what)
        };
        let (told, other, ok) = (hears("first"), hears("second"), hears("OK"));
        let first = TextInput::new().on_submit(move || {
            told();
            flash();
        });
        let ok = Button::new("OK").role(ButtonRole::Default).on_click(ok);
        let second = TextInput::new().on_submit(other);
        Column::new().child(first).child(second).child(ok).into()
    });
    let fields: Vec<WidgetId> = {
        let ids = driver.widget_ids().into_iter();
        let field = |id: &WidgetId| {
            let its = driver.snapshot(*id);
            its.is_some_and(|its| its.kind == WidgetKind::TextInput)
        };
        ids.filter(field).collect()
    };
    let focus = |driver: &mut MacosTestDriver, n: usize| {
        let field = driver.input_view(fields[n]).expect("its view");
        window.makeFirstResponder(Some(&field));
        driver.pump(SETTLE);
    };
    let enter = |driver: &mut MacosTestDriver, repeats: bool| {
        let event = key_down(&window, "\r", 36, PLAIN, repeats);
        NSApplication::sharedApplication(MainThreadMarker::new().unwrap()).sendEvent(&event);
        driver.pump(SETTLE);
        heard.take()
    };
    focus(&mut driver, 0);
    assert_eq!(enter(&mut driver, false), ["first"]);
    came(&mut driver, true);
    for _ in 0..2 {
        focus(&mut driver, 1);
        assert_eq!(enter(&mut driver, true), ["second", "OK"], "elsewhere");
        focus(&mut driver, 0);
        assert_eq!(enter(&mut driver, true), [""; 0], "held on");
    }
    assert_eq!(enter(&mut driver, false), ["first", "OK"], "another press");
    assert_eq!(enter(&mut driver, true), ["first", "OK"], "with no dialog");
}

/// What AppKit follows itself is over for good once a dialog came: it does
/// not go on when the dialog goes before the button is let go.
fn a_drag_is_over_when_the_dialog_goes_too() {
    for loses in [false, true] {
        let value = signal(0.0);
        let (mut driver, _) = boot(move || {
            effect(move || {
                if value.get() > 0.0 {
                    notice();
                }
            });
            Column::new()
                .child(Slider::new(0.0, 100.0).bind(value))
                .into()
        });
        let view = driver.view(only(&driver, WidgetKind::Slider)).unwrap();
        let slider = view.clone().downcast::<objc2_app_kit::NSSlider>();
        let slider = slider.expect("a slider");
        let (w, y) = (view.bounds().size.width, view.bounds().size.height / 2.0);
        let to = [0.4, 0.6, 0.8].map(|part| NSPoint::new(w * part, y));
        LOSES.set(loses);
        drag_with_a_rest(&mut driver, &view, NSPoint::new(w * 0.2, y), &to);
        let has = value.get_untracked();
        LOSES.set(false);
        assert!(QUIET.get(), "no dialog came");
        assert!(has > 0.0 && has < 45.0, "{has}, loses: {loses}");
        assert!((slider.doubleValue() - has).abs() < 0.01, "it shows {has}");
        // The next one is not: the same drag with no dialog goes to its end.
        drag_with_a_rest(&mut driver, &view, NSPoint::new(w * 0.4, y), &to);
        let has = value.get_untracked();
        assert!(has > 60.0, "{has}, loses: {loses}");
    }

    let sizes: Heard<f32> = Rc::default();
    let hears = sizes.clone();
    let (mut driver, _) = boot(move || {
        let hears = hears.clone();
        let pane = |name| Pane::new(Text::new(name)).limits(50.0, 450.0);
        let split = SplitView::new().pane(pane("One").size(200.0));
        let split = split.pane(pane("Two")).on_change(move |change| {
            hears.borrow_mut().push(change.sizes[0]);
            notice();
        });
        split.into()
    });
    let id = only(&driver, WidgetKind::SplitView);
    let view = driver.view(id).unwrap();
    let at = f64::from(driver.split_divider_x(id, 0).expect("a divider")) + 0.5;
    let y = view.bounds().size.height / 2.0;
    let to = [230.0, 260.0, 290.0].map(|x| NSPoint::new(x, y));
    drag_with_a_rest(&mut driver, &view, NSPoint::new(at, y), &to);
    assert!(QUIET.get(), "no dialog came");
    assert_eq!(sizes.borrow().len(), 1, "{:?}", sizes.borrow());
    assert_eq!(driver.split_divider_x(id, 0).unwrap(), sizes.borrow()[0]);
}

/// The toolbar is pressed as a dialog comes and goes: the press runs nothing,
/// and the next one does.
fn a_press_on_the_toolbar_is_over_too() {
    let clicks = Rc::new(Cell::new(0));
    let clicked = clicks.clone();
    NOTICE.take();
    QUIET.set(false);
    let content = || Button::new("Open").on_click(notice).into();
    let window = Window::new("Behind", content).size(500.0, 400.0);
    let window = window.toolbar(move || {
        let clicked = clicked.clone();
        // A toggle: a button of ours, which can be pressed.
        let bold = ToolbarItem::button("Bold").checked(false);
        Toolbar::new().item(bold.on_action(move || clicked.set(clicked.get() + 1)))
    });
    let mut driver = driver(App::new().window(window));
    make_key(&mut driver, MAIN);
    let open = driver.view(only(&driver, WidgetKind::Button));
    OPEN.set(inside::<NSButton>(&open.expect("its view")));
    let item = driver.toolbar_model(MAIN)[0].id;
    let native = driver.toolbar_item(MAIN, item).expect("the item");
    let button = native.view().expect("a toggle's button");
    let hold = |driver: &mut MacosTestDriver, comes: bool| {
        let size = button.bounds().size;
        let middle = NSPoint::new(size.width / 2.0, size.height / 2.0);
        let at = button.convertPoint_toView(middle, None);
        let number = button.window().expect("its window").windowNumber();
        let handle = driver.core().handle();
        let others = std::thread::spawn(move || {
            let step = |step: Box<dyn FnOnce() + Send>| {
                std::thread::sleep(std::time::Duration::from_millis(200));
                handle.run_on_ui(step).expect("the app runs");
            };
            if comes {
                let click = |open: &NSButton| unsafe { open.performClick(None) };
                step(Box::new(move || {
                    OPEN.with(|o| click(o.borrow().as_ref().unwrap()))
                }));
                step(Box::new(|| NOTICE.take().expect("a dialog").close()));
            }
            step(Box::new(move || {
                let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
                app.postEvent_atStart(&mouse(NSEventType::LeftMouseUp, at, number), false);
            }));
        });
        let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
        app.sendEvent(&mouse(NSEventType::LeftMouseDown, at, number));
        others.join().unwrap();
        driver.pump(SETTLE);
    };
    hold(&mut driver, true);
    assert_eq!(clicks.get(), 0);
    hold(&mut driver, false);
    assert_eq!(clicks.get(), 1);
}

/// A drag that a dialog ended scrolls no cells, past the edge.
fn a_drag_over_cells_that_is_over_scrolls_nothing() {
    let handle = Rc::new(RefCell::new(None));
    let out = handle.clone();
    let (mut driver, _) = boot(move || {
        let handle = CellGridHandle::new();
        *out.borrow_mut() = Some(handle.clone());
        let size = GridSize::Fixed {
            columns: 20,
            rows: 6,
        };
        let grid = CellGrid::new(&handle).size(size);
        let grid = grid.history(History::Lines(1000)).on_input(|_| {});
        let open = Button::new("Open").on_click(notice);
        Column::new().child(open).child(grid).into()
    });
    let handle = handle.borrow().clone().expect("the grid's handle");
    handle.update(|f| {
        for _ in 0..200 {
            f.scroll(0..6, 1);
        }
    });
    let id = only(&driver, WidgetKind::CellGrid);
    let line = |driver: &MacosTestDriver| driver.cells_scrolled_line(id).unwrap();
    wait_for(&mut driver, "the lines in the grid", |d| line(d) == 200.0);
    let last = line(&driver);
    let (x, y) = middle(&driver, id);
    let primary = PointerButton::Primary;
    let past = |driver: &mut MacosTestDriver| {
        for by in [200.0, 210.0, 220.0] {
            driver.pointer_move(MAIN, x, y - by).unwrap();
            driver.pump(SETTLE);
        }
    };
    driver.pointer_down(MAIN, x, y, primary).unwrap();
    driver.perform(only(&driver, WidgetKind::Button), NativeAction::Click);
    driver.pump(SETTLE);
    assert!(shown(), "no dialog");
    past(&mut driver);
    assert_eq!(line(&driver), last);
    close(&mut driver);
    past(&mut driver);
    driver.pointer_up(MAIN, x, y - 220.0, primary).unwrap();
    assert_eq!(line(&driver), last);
    // Without a dialog it does.
    driver.pointer_down(MAIN, x, y, primary).unwrap();
    past(&mut driver);
    driver.pointer_up(MAIN, x, y - 220.0, primary).unwrap();
    assert!(line(&driver) < last, "{}", line(&driver));
}

/// A number is typed, and a cell grid pressed: the grid takes the focus, and
/// so the field its number, which has a dialog come before the press counts.
fn a_press_on_cells_that_takes_a_number_is_none() {
    for flashes in [false, true] {
        let heard: Heard<f64> = Rc::default();
        let hears = heard.clone();
        let (mut driver, window) = boot(move || {
            let hears = hears.clone();
            let field = NumberInput::new(0.0, 100.0).value(|| 1.0);
            let field = field.on_change(move |v| {
                hears.borrow_mut().push(v);
                come(flashes);
            });
            let size = GridSize::Fixed {
                columns: 20,
                rows: 4,
            };
            let grid = CellGrid::new(&CellGridHandle::new()).size(size);
            let grid = grid.mouse(CellMouse::Report).on_input(|_| {});
            Column::new().child(field).child(grid).into()
        });
        let grid = only(&driver, WidgetKind::CellGrid);
        let field = driver.input_view(only(&driver, WidgetKind::NumberInput));
        window.makeFirstResponder(Some(&field.expect("its view")));
        driver.pump(SETTLE);
        press(&mut driver, &window, "7", 26, PLAIN);
        driver.record_cells_events(grid).unwrap();
        let at = middle(&driver, grid);
        click(&mut driver, at);
        assert_eq!(*heard.borrow(), [7.0]);
        let presses = |driver: &mut MacosTestDriver| {
            let events = driver.take_cells_events(grid).unwrap().into_iter();
            events.filter(|e| matches!(e, Event::Pointer(_))).count()
        };
        assert_eq!(presses(&mut driver), 0);
        came(&mut driver, flashes);
        click(&mut driver, at);
        assert_eq!(presses(&mut driver), 2);
    }
}

/// The first change of a column's width has a dialog come.
fn a_columns_edge_stays() {
    let layout = signal(TableLayout::default());
    let widths: Heard<f32> = Rc::default();
    let hears = widths.clone();
    let (mut driver, window) = boot(move || {
        let hears = hears.clone();
        effect(move || {
            if let Some(width) = layout.with(|l| l.widths.first().map(|w| w.1)) {
                hears.borrow_mut().push(width);
                notice();
            }
        });
        let cell = |i: &u32| TableCell::text(format!("Row {i}"));
        let table = Table::new(|| (0..5u32).collect(), |i: &u32| *i).label("Rows");
        let table = table.column(TableColumn::new("name", "Name", cell).width(
            TableColumnWidth::Flexible {
                min: Some(50.0.into()),
                ideal: Some(100.0.into()),
                max: None,
            },
        ));
        let table = table.column(TableColumn::new("other", "Other", cell));
        table.layout(layout).into()
    });
    let view = table_view(&driver, only(&driver, WidgetKind::Table));
    // AppKit takes no made-up press on a header's edge: what it does to the
    // column for each step of the drag, with a header that says it does.
    let mtm = MainThreadMarker::new().unwrap();
    let header: Retained<DraggedHeader> =
        // SAFETY: the superclass's designated initializer.
        unsafe { msg_send![DraggedHeader::alloc(mtm), initWithFrame: view.headerView().unwrap().frame()] };
    view.setHeaderView(Some(&header));
    let column = view.tableColumns().objectAtIndex(0);
    for width in [130.0, 160.0, 190.0] {
        column.setWidth(width);
        driver.pump(SETTLE);
    }
    assert!(shown(), "no dialog");
    assert_eq!(*widths.borrow(), [130.0]);
    assert_eq!(column.width(), 130.0);
    close(&mut driver);
    column.setWidth(160.0);
    assert_eq!(*widths.borrow(), [130.0, 160.0]);
    close(&mut driver);
    // The dialog comes and goes while the edge is held.
    let (core, dragged) = (driver.core().handle(), column.clone());
    DRAG.set(Some(Box::new(move || {
        dragged.setWidth(200.0);
        assert!(shown(), "no dialog");
        let close = || NOTICE.take().expect("a dialog").close();
        core.run_on_ui(close).expect("it closes");
        let rest = NSDate::dateWithTimeIntervalSinceNow(0.2);
        NSRunLoop::currentRunLoop().runUntilDate(&rest);
        assert!(!shown());
        QUIET.set(true);
        dragged.setWidth(230.0);
    })));
    let middle = NSPoint::new(20.0, header.bounds().size.height / 2.0);
    let at = header.convertPoint_toView(middle, None);
    let press = mouse(NSEventType::LeftMouseDown, at, window.windowNumber());
    NSApplication::sharedApplication(mtm).sendEvent(&press);
    driver.pump(SETTLE);
    assert!(QUIET.get(), "the header had no press");
    assert_eq!(*widths.borrow(), [130.0, 160.0, 200.0]);
    assert_eq!(column.width(), 200.0);
}

thread_local! {
    /// What a [`DraggedHeader`] does once it is pressed.
    static DRAG: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
}

define_class!(
    // SAFETY: NSTableHeaderView has no subclassing requirements; no `Drop`.
    #[unsafe(super(NSTableHeaderView))]
    #[thread_kind = MainThreadOnly]
    #[name = "AluTestDraggedHeader"]
    /// A header whose first column's edge is dragged.
    struct DraggedHeader;

    impl DraggedHeader {
        #[unsafe(method(resizedColumn))]
        fn resized_column(&self) -> isize {
            0
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {
            if let Some(drag) = DRAG.take() {
                drag();
            }
        }
    }
);

fn a_slider_stays() {
    let value = signal(0.0);
    let (mut driver, _) = boot(move || {
        effect(move || {
            if value.get() > 0.0 {
                notice();
            }
        });
        Column::new()
            .child(Slider::new(0.0, 100.0).bind(value))
            .into()
    });
    let view = driver.view(only(&driver, WidgetKind::Slider)).unwrap();
    let slider = view
        .clone()
        .downcast::<objc2_app_kit::NSSlider>()
        .expect("a slider");
    let (w, y) = (view.bounds().size.width, view.bounds().size.height / 2.0);
    let to = [0.4, 0.6, 0.8].map(|part| NSPoint::new(w * part, y));
    drag(&mut driver, &view, NSPoint::new(w * 0.2, y), &to);
    let (has, shows) = (value.get_untracked(), slider.doubleValue());
    assert!(shown(), "no dialog");
    assert!(has < 40.0, "{has}");
    assert_eq!(shows, has);
}

fn a_divider_stays() {
    let heard: Heard<f32> = Rc::default();
    let hears = heard.clone();
    let (mut driver, _) = boot(move || {
        let hears = hears.clone();
        let pane = |name| Pane::new(Text::new(name)).limits(50.0, 450.0);
        let split = SplitView::new()
            .pane(pane("One").size(200.0))
            .pane(pane("Two"));
        let split = split.on_change(move |change| {
            hears.borrow_mut().push(change.sizes[0]);
            notice();
        });
        split.into()
    });
    let id = only(&driver, WidgetKind::SplitView);
    let view = driver.view(id).unwrap();
    let at = f64::from(driver.split_divider_x(id, 0).expect("a divider")) + 0.5;
    let y = view.bounds().size.height / 2.0;
    let to = [230.0, 260.0, 290.0].map(|x| NSPoint::new(x, y));
    drag(&mut driver, &view, NSPoint::new(at, y), &to);
    let shown = driver.split_divider_x(id, 0).unwrap();
    assert_eq!(heard.borrow().len(), 1, "{:?}", heard.borrow());
    assert_eq!(shown, heard.borrow()[0]);
}

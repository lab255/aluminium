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
use aluminium_core::protocol::{Event, PointerEvent, PointerMask, PointerPhase};
use aluminium_core::view::{show_modal_overlay, OverlayHandle, OverlayPlacement};
use aluminium_core::{WidgetId, WidgetKind, WindowId};
use aluminium_macos::MacosTestDriver;
use objc2::rc::Retained;
use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSEvent, NSEventModifierFlags, NSEventType, NSStepper, NSTableHeaderView,
    NSTableView, NSView, NSWindow,
};
use objc2_foundation::{NSDate, NSPoint, NSRunLoop};

use super::behind::inside;
use super::common::{driver, make_key, only, SETTLE};
use super::focus::{press, PLAIN};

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
        "behind_again::a_press_from_before_clicks_nothing_after",
        a_press_from_before_clicks_nothing_after,
    ),
    (
        "behind_again::a_drag_over_cells_ends",
        a_drag_over_cells_ends,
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
    ("behind_again::a_divider_stays", a_divider_stays),
];

const MAIN: WindowId = WindowId(1);

thread_local! {
    /// No dialog is to come.
    static QUIET: Cell<bool> = const { Cell::new(false) };
    static NOTICE: RefCell<Option<OverlayHandle>> = const { RefCell::new(None) };
}

/// Open a dialog with nothing in it, once.
fn notice() {
    if !QUIET.get() && NOTICE.with(|n| n.borrow().is_none()) {
        let shown = show_modal_overlay(OverlayPlacement::Center, || Text::new("Notice").into());
        NOTICE.set(Some(shown));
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
/// that came goes meanwhile.
fn drag_with_a_rest(driver: &mut MacosTestDriver, view: &NSView, from: NSPoint, to: &[NSPoint]) {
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
    let heard: Heard<f64> = Rc::default();
    let hears = heard.clone();
    let (mut driver, window) = boot(move || {
        let hears = hears.clone();
        let field = NumberInput::new(0.0, 100.0).value(|| 1.0).step(1.0);
        let field = field.on_change(move |v| {
            hears.borrow_mut().push(v);
            notice();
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
    assert!(shown(), "no dialog");
    assert_eq!(heard.borrow().len(), 1);
}

/// One click selects a row and activates it: never with a dialog there, which
/// the selection has come. What activated is told whether it was.
fn a_click_that_selects_does_not_activate_too() {
    for composed in [true, false] {
        let selected = signal(None::<u32>);
        let opened: Heard<bool> = Rc::default();
        let opens = opened.clone();
        let (mut driver, _) = boot(move || {
            effect(move || {
                if selected.get().is_some() {
                    notice();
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
        assert!(shown(), "no dialog");
        assert!(opened.borrow().is_empty(), "composed: {composed}");
        // Another click, once it has closed, does both.
        close(&mut driver);
        QUIET.set(true);
        click(&mut driver, (at.0, at.1 + 30.0));
        assert_ne!(selected.get_untracked(), Some(2));
        assert_eq!(opened.borrow().len(), 1, "composed: {composed}");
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
    let selected = signal(None::<u32>);
    let heard: Heard<f64> = Rc::default();
    let hears = heard.clone();
    let (mut driver, window) = boot(move || {
        let hears = hears.clone();
        let field = NumberInput::new(0.0, 100.0).value(|| 1.0);
        let field = field.on_change(move |v| {
            hears.borrow_mut().push(v);
            notice();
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
    close(&mut driver);
    click(&mut driver, at);
    assert_eq!(selected.get_untracked(), Some(2));
}

/// A surface that is pressed, or dragged, has a dialog come: that ends what
/// the user does to it, where it was last heard of.
fn a_press_ends_with_cancel() {
    for on in [PointerPhase::Down, PointerPhase::Move, PointerPhase::Up] {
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
                    notice();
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
        use PointerPhase::{Cancel, Down, Move, Up};
        let expected = match on {
            Down => vec![(Down, 100.0), (Cancel, 100.0)],
            Move => vec![(Down, 100.0), (Move, 110.0), (Cancel, 110.0)],
            _ => vec![(Down, 100.0), (Move, 110.0), (Move, 120.0), (Up, 120.0)],
        };
        assert_eq!(*heard.borrow(), expected, "on {on:?}");
        assert_eq!(clicks.get(), 0, "clicked, on {on:?}");
        close(&mut driver);
        QUIET.set(true);
        driver
            .pointer_down(MAIN, x, y, PointerButton::Primary)
            .unwrap();
        driver
            .pointer_up(MAIN, x, y, PointerButton::Primary)
            .unwrap();
        assert_eq!(clicks.get(), 1);
    }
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

/// A program in a cell grid that hears of the pointer hears no more of a
/// drag; one that selects selects no more.
fn a_drag_over_cells_ends() {
    let heard: Heard<String> = Rc::default();
    let hears = heard.clone();
    let (mut driver, _) = boot(move || {
        let hears = hears.clone();
        let size = GridSize::Fixed {
            columns: 20,
            rows: 4,
        };
        let grid = CellGrid::new(&CellGridHandle::new()).size(size);
        let grid = grid.mouse(CellMouse::Report).on_input(move |input| {
            if let CellInput::Pointer(p) = input {
                hears.borrow_mut().push(format!("{:?}", p.action));
                notice();
            }
        });
        grid.into()
    });
    let id = only(&driver, WidgetKind::CellGrid);
    driver.record_cells_events(id).unwrap();
    let (x, y) = middle(&driver, id);
    driver
        .pointer_down(MAIN, x, y, PointerButton::Primary)
        .unwrap();
    driver.pointer_move(MAIN, x + 60.0, y).unwrap();
    driver
        .pointer_up(MAIN, x + 60.0, y, PointerButton::Primary)
        .unwrap();
    driver.pump(SETTLE);
    let events = driver.take_cells_events(id).unwrap();
    let phases = events.iter().filter_map(|e| match e {
        Event::Pointer(p) => Some(p.phase),
        _ => None,
    });
    let phases: Vec<_> = phases.collect();
    assert_eq!(phases, [PointerPhase::Down, PointerPhase::Cancel]);
    assert_eq!(heard.borrow().len(), 1, "{:?}", heard.borrow());
}

/// What AppKit follows itself is over for good once a dialog came: it does
/// not go on when the dialog goes before the button is let go.
fn a_drag_is_over_when_the_dialog_goes_too() {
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
    drag_with_a_rest(&mut driver, &view, NSPoint::new(w * 0.2, y), &to);
    let has = value.get_untracked();
    assert!(QUIET.get(), "no dialog came");
    assert!(has > 0.0 && has < 45.0, "{has}");
    assert!((slider.doubleValue() - has).abs() < 0.01, "it shows {has}");
    // The next drag is one.
    drag(&mut driver, &view, NSPoint::new(w * 0.4, y), &to);
    assert!(value.get_untracked() > 60.0);

    drop(driver);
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
        let item = ToolbarItem::button("Delete");
        Toolbar::new().item(item.on_action(move || clicked.set(clicked.get() + 1)))
    });
    let mut driver = driver(App::new().window(window));
    make_key(&mut driver, MAIN);
    let item = driver.toolbar_model(MAIN)[0].id;
    // Above the content.
    let primary = PointerButton::Primary;
    driver.pointer_down(MAIN, 250.0, -10.0, primary).unwrap();
    driver.perform(only(&driver, WidgetKind::Button), NativeAction::Click);
    driver.pump(SETTLE);
    assert!(shown(), "no dialog");
    close(&mut driver);
    let native = driver.toolbar_item(MAIN, item).expect("the item");
    let target = native.target();
    let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
    let run = || {
        // SAFETY: the item's own action, with the item as its sender.
        unsafe { app.sendAction_to_from(sel!(aluToolbarItem:), target.as_deref(), Some(&native)) }
    };
    run();
    driver.pump(SETTLE);
    assert_eq!(clicks.get(), 0);
    driver.pointer_up(MAIN, 250.0, -10.0, primary).unwrap();
    run();
    driver.pump(SETTLE);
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
    driver.pump(SETTLE);
    let id = only(&driver, WidgetKind::CellGrid);
    let line = |driver: &MacosTestDriver| driver.cells_scrolled_line(id).unwrap();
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
    let heard: Heard<f64> = Rc::default();
    let hears = heard.clone();
    let (mut driver, window) = boot(move || {
        let hears = hears.clone();
        let field = NumberInput::new(0.0, 100.0).value(|| 1.0);
        let field = field.on_change(move |v| {
            hears.borrow_mut().push(v);
            notice();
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
    assert!(shown(), "no dialog");
    let presses = |driver: &mut MacosTestDriver| {
        let events = driver.take_cells_events(grid).unwrap().into_iter();
        events.filter(|e| matches!(e, Event::Pointer(_))).count()
    };
    assert_eq!(presses(&mut driver), 0);
    close(&mut driver);
    click(&mut driver, at);
    assert_eq!(presses(&mut driver), 2);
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

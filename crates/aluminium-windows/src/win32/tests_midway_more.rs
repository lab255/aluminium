//! More of a dialog that comes in the middle of something the user does
//! (`modals::Began`), of what the app does then to the thing itself, and of
//! the focus and the pointer that go while the state is borrowed.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use aluminium_core::components::content::{
    Cell as TableCell, RowsHandle, Table, TableColumn, TableColumnWidth,
};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    AlertBehavior, AlertButton, AlertOptions, ButtonRole, Event, Key, Modifiers, Mutation,
    PointerPhase, WidgetId, WidgetKind, WindowId,
};
use aluminium_core::show_alert;

use super::content::{Half, Win32Content};
use super::driver_front::bring_to_front;
use super::tests::{nth, serial, start, SETTLE};
use super::tests_command_bar::W;
use super::tests_midway::{at, capture, close_notice, ending, midway, notice, Answer};
use super::tests_refused_changes::{element, pattern, send};
use super::text::get_window_text;

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Controls::{EM_SETSEL, TBM_SETPOS};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
};

fn grid(handle: &CellGridHandle) -> CellGrid {
    let size = GridSize::Fixed {
        columns: 20,
        rows: 4,
    };
    CellGrid::new(handle).size(size)
}

/// The phases that widget `id` told, but for moves.
fn told_of(id: WidgetId, mut events: Vec<Event>) -> Vec<PointerPhase> {
    events.retain(|e| matches!(e, Event::Pointer(e) if e.id == id));
    ending(&events)
}

/// The middle of the scroll indicator of grid `id`, whose window is `hwnd`.
fn on_thumb(shared: &Win32Content, id: WidgetId, hwnd: HWND) -> (i32, i32) {
    let track = super::cell_grid::track(hwnd, super::cell_grid::dpi(shared, id));
    let thumb = super::cell_grid::read(shared, id, |g| g.bar.thumb(g.extent(), &track));
    let thumb = thumb.flatten().expect("a scroll indicator");
    let (x, y) = (thumb.x + thumb.width / 2.0, thumb.y + thumb.height / 2.0);
    (x as i32, y as i32)
}

/// A press sent to the scroll indicator of a grid that a dialog is over holds
/// nothing.
#[test]
fn a_press_on_a_grids_indicator_behind_the_dialog_holds_nothing() {
    let _serial = serial();
    let handle = CellGridHandle::new();
    let shows = handle.clone();
    let mut on = midway(move || grid(&shows).height(120.0).into());
    let mut line = 0;
    handle.update(|f| super::cell_grid::tests::write_lines(f, &mut line, 300));
    on.driver.run_for(Duration::from_millis(100));
    let id = nth(&on.driver, WidgetKind::CellGrid, 0);
    let hwnd = on.driver.hwnd(id).unwrap();
    let shared = on.driver.session().shared.clone();
    let (x, y) = on_thumb(&shared, id, hwnd);
    for covered in [false, true] {
        if covered {
            on.open();
        }
        send(hwnd, WM_LBUTTONDOWN, 1, at(x, y));
        let held = if covered { HWND::default() } else { hwnd };
        assert_eq!(capture(), held, "covered {covered}");
        send(hwnd, WM_LBUTTONUP, 0, at(x, y));
    }
}

/// Another button pressed and let go while a grid's content or its scroll
/// indicator is dragged ends nothing.
#[test]
fn another_button_ends_no_drag_of_a_grid() {
    let _serial = serial();
    for bar in [false, true] {
        let handle = CellGridHandle::new();
        let shows = handle.clone();
        let mut on = midway(move || {
            let grid = grid(&shows).mouse(CellMouse::Report).height(120.0);
            grid.on_input(|_| {}).into()
        });
        let mut line = 0;
        handle.update(|f| super::cell_grid::tests::write_lines(f, &mut line, 300));
        on.driver.run_for(Duration::from_millis(100));
        let id = nth(&on.driver, WidgetKind::CellGrid, 0);
        let hwnd = on.driver.hwnd(id).unwrap();
        let shared = on.driver.session().shared.clone();
        let (x, y) = match bar {
            false => (20, 10),
            true => on_thumb(&shared, id, hwnd),
        };
        let value = || super::cell_grid::read(&shared, id, |g| g.value).unwrap();
        on.driver.take_events();
        send(hwnd, WM_LBUTTONDOWN, 1, at(x, y));
        send(hwnd, WM_MBUTTONDOWN, 0x11, at(x, y));
        send(hwnd, WM_MBUTTONUP, 1, at(x, y));
        assert_eq!(capture(), hwnd, "bar {bar}: the pointer is still held");
        let before = value();
        let up = if bar { -20 } else { 5 };
        send(hwnd, WM_MOUSEMOVE, 1, at(x, y + up));
        assert_eq!(value() != before, bar, "bar {bar}");
        if !bar {
            let told = on.driver.take_events();
            let counts = told.iter().filter_map(|e| match e {
                Event::Pointer(e) if e.phase == PointerPhase::Move => Some(e.click_count),
                _ => None,
            });
            let counts: Vec<_> = counts.collect();
            assert_eq!(told_of(id, told.clone()), [PointerPhase::Down]);
            assert!(
                !counts.is_empty() && counts.iter().all(|n| *n == 0),
                "{told:?}"
            );
        }
        send(hwnd, WM_LBUTTONUP, 0, at(x, y + up));
        assert_eq!(capture(), HWND::default(), "bar {bar}");
        let told = told_of(id, on.driver.take_events());
        let expected: &[PointerPhase] = if bar { &[] } else { &[PointerPhase::Up] };
        assert_eq!(told, expected);
    }
}

/// A press takes the pointer from a surface that held it, and the app opens a
/// dialog as it hears that: the press is none, and nothing is told of its end.
#[test]
fn a_press_that_opens_a_dialog_by_the_capture_is_none() {
    let _serial = serial();
    for kind in [WidgetKind::Surface, WidgetKind::CellGrid] {
        for answer in Answer::ALL {
            let mut on = midway(move || {
                let pad = || Surface::new().width(200.0).height(60.0);
                let held = pad().on_pointer(move |e| {
                    if e.phase == PointerPhase::Cancel {
                        answer.give();
                    }
                });
                let next: View = match kind {
                    WidgetKind::Surface => pad().on_pointer(|_| {}).into(),
                    _ => grid(&CellGridHandle::new())
                        .mouse(CellMouse::Report)
                        .on_input(|_| {})
                        .into(),
                };
                Column::new().child(held).child(next).into()
            });
            let held = on.hwnd(WidgetKind::Surface, 0);
            let n = usize::from(kind == WidgetKind::Surface);
            let next = nth(&on.driver, kind, n);
            let hwnd = on.driver.hwnd(next).unwrap();
            send(held, WM_LBUTTONDOWN, 1, at(20, 10));
            assert_eq!(capture(), held);
            on.driver.take_events();
            send(hwnd, WM_LBUTTONDOWN, 1, at(20, 10));
            let at_once = capture();
            on.driver.run_for(Duration::from_millis(50));
            answer.was_given(&on, "the capture");
            let told = told_of(next, on.driver.take_events());
            if answer.comes() {
                assert_eq!(told, [], "{kind:?}, {answer:?}");
                assert_eq!(at_once, HWND::default(), "{kind:?}, {answer:?}");
            } else {
                assert_eq!(told, [PointerPhase::Down], "{kind:?}");
                assert_eq!(at_once, hwnd, "{kind:?}");
            }
            send(hwnd, WM_LBUTTONUP, 0, at(20, 10));
            let told = told_of(next, on.driver.take_events());
            assert_eq!(told.len(), usize::from(!answer.comes()), "{told:?}");
            assert!(on.driver.take_error().is_none());
        }
    }
}

/// A key goes to what has the focus and then further: a surface is clicked, the
/// default button is. Not when the app opened a dialog at the first.
#[test]
fn a_key_that_opens_a_dialog_goes_no_further() {
    let _serial = serial();
    for (kind, key) in [
        (WidgetKind::Surface, Key::Space),
        (WidgetKind::TextInput, Key::Enter),
    ] {
        for answer in Answer::ALL {
            let clicks = Rc::new(Cell::new(0));
            let counts = clicks.clone();
            let mut on = midway(move || {
                let counts = counts.clone();
                let click = move || counts.set(counts.get() + 1);
                match kind {
                    WidgetKind::Surface => Surface::new()
                        .width(200.0)
                        .height(40.0)
                        .focusable(true)
                        .on_key_down(move |_, _| answer.give())
                        .on_click(click)
                        .into(),
                    _ => Column::new()
                        .child(TextInput::new().on_submit(move || answer.give()))
                        .child(Button::new("OK").role(ButtonRole::Default).on_click(click))
                        .into(),
                }
            });
            let first = nth(&on.driver, kind, 0);
            on.driver.perform(first, NativeAction::Focus);
            on.driver.pump(SETTLE);
            on.driver.key_press(W, key, Modifiers::NONE).unwrap();
            on.driver.run_for(Duration::from_millis(50));
            answer.was_given(&on, "a key");
            assert_eq!(
                clicks.get(),
                u32::from(!answer.comes()),
                "{kind:?}, {answer:?}"
            );
        }
    }
}

/// The app asks for the clipboard twice, and opens a dialog at the first: the
/// second brings nothing.
#[test]
fn a_second_paste_brings_nothing_after_the_dialog() {
    let _serial = serial();
    for answer in Answer::ALL {
        let heard: Rc<RefCell<Vec<String>>> = Rc::default();
        let hears = heard.clone();
        let mut on = midway(move || {
            let hears = hears.clone();
            grid(&CellGridHandle::new())
                .on_input(move |input| {
                    if let CellInput::Paste(text) = input {
                        hears.borrow_mut().push(text);
                        if hears.borrow().len() == 1 {
                            answer.give();
                        }
                    }
                })
                .into()
        });
        let id = nth(&on.driver, WidgetKind::CellGrid, 0);
        let shared = on.driver.session().shared.clone();
        {
            let mut services = shared.appliance.services.borrow_mut();
            services.stub.as_mut().unwrap().clipboard = Some("pasted".into());
        }
        let paste = || Mutation::PasteCells { id };
        on.driver.apply_mutations(vec![paste(), paste()]).unwrap();
        on.driver.run_for(Duration::from_millis(100));
        answer.was_given(&on, "a paste");
        let expected = if answer.comes() {
            "pasted"
        } else {
            "pastedpasted"
        };
        assert_eq!(heard.take().concat(), expected, "{answer:?}");
    }
}

/// Three inputs wait in the queue: at the click the app opens a dialog, at the
/// slider's value it closes it. The second click was made before either, so it
/// is late, though no dialog is there when its turn comes.
#[test]
fn a_click_in_the_queue_is_late_when_the_dialog_is_gone_again() {
    let _serial = serial();
    for opens in [true, false] {
        let clicks = Rc::new(Cell::new(0));
        let closed = Rc::new(Cell::new(0));
        let (clicked, closes) = (clicks.clone(), closed.clone());
        let mut on = midway(move || {
            let (clicked, closes) = (clicked.clone(), closes.clone());
            let click = move || {
                clicked.set(clicked.get() + 1);
                if opens {
                    notice();
                }
            };
            let change = move |_| {
                closes.set(closes.get() + 1);
                close_notice();
            };
            Column::new()
                .child(Button::new("Erase").on_click(click))
                .child(Slider::new(0.0, 10.0).value(|| 0.0).on_change(change))
                .into()
        });
        let button = nth(&on.driver, WidgetKind::Button, 0);
        let slider = nth(&on.driver, WidgetKind::Slider, 0);
        let shared = on.driver.session().shared.clone();
        let value = Event::ValueChanged {
            id: slider,
            value: 4.0,
        };
        for event in [
            Event::Clicked { id: button },
            value,
            Event::Clicked { id: button },
        ] {
            super::dispatch::push(&shared, event);
        }
        super::dispatch::pump(&shared.shell.shared);
        on.driver.run_for(Duration::from_millis(50));
        assert_eq!(closed.get(), 1, "the slider told its value");
        assert_eq!(clicks.get(), if opens { 1 } else { 2 }, "opens: {opens}");
        assert!(on.modals_are_gone());
    }
}

/// Two clicks wait in the queue, and at the first the app asks for an alert.
/// The second was made before it, so it is late if the alert blocks the window,
/// and the app hears of no click behind an alert that is not on screen yet.
#[test]
fn a_click_in_the_queue_is_late_when_the_app_asks_for_an_alert() {
    let _serial = serial();
    for (behavior, heard) in [
        (AlertBehavior::Block, 1),
        (AlertBehavior::BlockApp, 1),
        (AlertBehavior::NonBlocking, 2),
    ] {
        let clicks = Rc::new(Cell::new(0));
        let answers = Rc::new(Cell::new(0));
        let (clicked, answered) = (clicks.clone(), answers.clone());
        let mut on = midway(move || {
            let (clicked, answered) = (clicked.clone(), answered.clone());
            let click = move || {
                clicked.set(clicked.get() + 1);
                let answered = answered.clone();
                let options = AlertOptions::new("Erase it?")
                    .button(AlertButton::new("OK").role(ButtonRole::Default))
                    .behavior(behavior);
                show_alert(options, move |_| answered.set(answered.get() + 1));
            };
            Button::new("Erase").on_click(click).into()
        });
        let button = nth(&on.driver, WidgetKind::Button, 0);
        for _ in 0..heard {
            on.driver.respond_to_next_alert(Some(0));
        }
        let shared = on.driver.session().shared.clone();
        for _ in 0..2 {
            super::dispatch::push(&shared, Event::Clicked { id: button });
        }
        super::dispatch::pump(&shared.shell.shared);
        on.driver.pump(SETTLE * 4);
        assert_eq!(clicks.get(), heard, "{behavior:?}");
        assert_eq!(answers.get(), heard, "{behavior:?}");
        // After it a click counts again.
        on.driver.respond_to_next_alert(Some(0));
        on.driver.perform(button, NativeAction::Click);
        on.driver.pump(SETTLE * 4);
        assert_eq!(clicks.get(), heard + 1, "{behavior:?}, after it");
        assert!(on.driver.take_error().is_none());
    }
}

/// Assistive technology puts the focus on a row, which takes it from a number
/// field: the app hears the number, and moves the rows or removes this one.
/// The row that was asked for is selected, or none.
#[test]
fn a_rows_focus_is_that_rows_after_the_app_moved_it() {
    let _serial = serial();
    for (rows, expected) in [
        (vec![0u32, 1, 2], Some(1)),
        (vec![1, 0, 2], Some(1)),
        (vec![2, 0, 1], Some(1)),
        (vec![0, 2], None),
        (vec![0], None),
    ] {
        let selected = signal(None::<u32>);
        let next = rows.clone();
        let mut on = midway(move || {
            let (value, shown) = (signal(1.0), signal(vec![0u32, 1, 2]));
            let next = next.clone();
            let number = NumberInput::new(0.0, 10.0)
                .value(move || value.get())
                .on_change(move |to| {
                    value.set(to);
                    shown.set(next.clone());
                });
            let name = TableColumn::new("name", "Name", |i: &u32| {
                TableCell::text(format!("Row {i}"))
            });
            let table = Table::new(move || shown.get(), |i: &u32| *i)
                .label("Rows")
                .column(name)
                .selection(selected);
            Column::new().child(number).child(table).into()
        });
        let field = nth(&on.driver, WidgetKind::NumberInput, 0);
        on.driver.perform(field, NativeAction::Focus);
        on.driver.pump(SETTLE);
        send(on.driver.hwnd(field).unwrap(), EM_SETSEL, 0, -1);
        on.driver
            .key_press(W, Key::Character('7'), Modifiers::NONE)
            .unwrap();
        let root = on.driver.window_hwnd(W).unwrap();
        // SAFETY: a plain call on a live object.
        let done = unsafe { element(root, Some("Row 1")).SetFocus() };
        on.driver.run_for(Duration::from_millis(100));
        assert_eq!(selected.get_untracked(), expected, "{rows:?}");
        assert_eq!(done.is_ok(), expected.is_some(), "{rows:?}: {done:?}");
        assert!(on.driver.take_error().is_none(), "{rows:?}");
    }
}

/// The most that a slow machine has to tell what it owes.
const LONG: Duration = Duration::from_secs(10);

/// The focus moves, and the pointer is let go, while the state is borrowed for a
/// change: no panic ends the session, and the app hears of it after.
#[test]
fn what_goes_while_the_state_is_borrowed_is_told_after() {
    let _serial = serial();
    let number = signal(1.0);
    let mut on = midway(move || {
        let table = Table::new(|| (0..3u32).collect(), |i: &u32| *i)
            .label("Rows")
            .column(TableColumn::new("name", "Name", |i: &u32| {
                TableCell::text(format!("Row {i}"))
            }));
        Column::new()
            .child(
                Surface::new()
                    .width(200.0)
                    .height(40.0)
                    .focusable(true)
                    .on_pointer(|_| {}),
            )
            .child(TextInput::new())
            .child(NumberInput::new(0.0, 10.0).bind(number))
            .child(
                grid(&CellGridHandle::new())
                    .mouse(CellMouse::Report)
                    .on_input(|_| {}),
            )
            .child(Button::new("Button").on_click(|| {}))
            .child(Checkbox::new("Check"))
            .child(table)
            .into()
    });
    let shared = on.driver.session().shared.clone();
    let kinds = [
        WidgetKind::Surface,
        WidgetKind::TextInput,
        WidgetKind::NumberInput,
        WidgetKind::CellGrid,
        WidgetKind::Button,
        WidgetKind::Checkbox,
        WidgetKind::Table,
    ];
    let halves = Half::BOTH.map(|half| kinds.map(|from| (half, from)));
    for (half, from) in halves.into_iter().flatten() {
        for to in kinds {
            if from == to {
                continue;
            }
            let [here, there] = [from, to].map(|kind| nth(&on.driver, kind, 0));
            on.driver.perform(here, NativeAction::Focus);
            on.driver.pump(SETTLE);
            assert_eq!(on.driver.focused(), Some(here));
            let typed = from == WidgetKind::NumberInput;
            if typed {
                number.set(1.0);
                on.driver.pump(SETTLE);
                send(on.driver.hwnd(here).unwrap(), EM_SETSEL, 0, -1);
                let seven = Key::Character('7');
                on.driver.key_press(W, seven, Modifiers::NONE).unwrap();
                // On a slow machine the press may still be in the queue, and would
                // come after the focus has gone.
                let edit = on.driver.hwnd(here).unwrap();
                on.driver.pump_until(LONG, |_| get_window_text(edit) == "7");
                assert_eq!(get_window_text(edit), "7", "{half:?}, to {to:?}");
            }
            let hwnd = on.driver.hwnd(there).unwrap();
            half.changing(&shared, || {
                // SAFETY: a focus change on a live window of this thread.
                let _ = unsafe { SetFocus(Some(hwnd)) };
            });
            on.driver.run_for(Duration::from_millis(50));
            // (Longer on a slow machine.)
            on.driver.pump_until(LONG, |driver| {
                let told = !typed || number.get_untracked() == 7.0;
                told && driver.focused() == Some(there)
            });
            let error = on.driver.take_error();
            assert!(error.is_none(), "{half:?}, {from:?} to {to:?}: {error:?}");
            assert_eq!(
                on.driver.focused(),
                Some(there),
                "{half:?}, {from:?} to {to:?}"
            );
            if typed {
                assert_eq!(number.get_untracked(), 7.0, "{half:?}, {from:?} to {to:?}");
            }
        }
    }
    let pressed = [WidgetKind::Surface, WidgetKind::CellGrid];
    let halves = Half::BOTH.map(|half| pressed.map(|kind| (half, kind)));
    for (half, kind) in halves.into_iter().flatten() {
        let id = nth(&on.driver, kind, 0);
        let hwnd = on.driver.hwnd(id).unwrap();
        send(hwnd, WM_LBUTTONDOWN, 1, at(20, 10));
        assert_eq!(capture(), hwnd, "{kind:?}");
        on.driver.take_events();
        half.changing(&shared, || {
            // SAFETY: the capture is this thread's.
            let _ = unsafe { ReleaseCapture() };
        });
        on.driver.run_for(Duration::from_millis(50));
        on.driver.pump_until(LONG, |driver| {
            let log = driver.session().shared.event_log.borrow();
            log.iter().flatten().any(
                |e| matches!(e, Event::Pointer(e) if e.id == id && e.phase == PointerPhase::Cancel),
            )
        });
        let error = on.driver.take_error();
        assert!(error.is_none(), "{half:?}, {kind:?}: {error:?}");
        let told = told_of(id, on.driver.take_events());
        assert_eq!(told, [PointerPhase::Cancel], "{half:?}, {kind:?}");
    }
}

/// Assistive technology scrolls a table both ways at once, and the app opens a
/// dialog as other rows show: it scrolls no further.
#[test]
fn a_table_is_not_scrolled_on_after_the_dialog() {
    let _serial = serial();
    for way in ["percent", "amount"] {
        for answer in Answer::ALL {
            let mut on = midway(move || {
                let rows = RowsHandle::new();
                let shown = rows.visible_rows();
                let given = Rc::new(Cell::new(false));
                effect(move || {
                    if shown.get().start > 0 && !given.replace(true) {
                        untrack(|| answer.give());
                    }
                });
                let wide = |id: &str| {
                    TableColumn::new(id, id, |i: &u32| TableCell::text(format!("Row {i}")))
                        .width(TableColumnWidth::Fixed(900.0.into()))
                };
                Table::new(|| (0..200u32).collect(), |i: &u32| *i)
                    .label("Rows")
                    .handle(&rows)
                    .column(wide("one"))
                    .column(wide("two"))
                    .into()
            });
            let table = nth(&on.driver, WidgetKind::Table, 0);
            let shared = on.driver.session().shared.clone();
            let hwnd = on.driver.hwnd(table).unwrap();
            let sideways = || super::table::read(&shared, table, |t| t.state.sideways()).unwrap();
            assert_eq!(sideways(), 0.0);
            let scroll: IUIAutomationScrollPattern =
                pattern(&element(hwnd, None), UIA_ScrollPatternId);
            let more = ScrollAmount_LargeIncrement;
            // SAFETY: plain calls on a live object.
            let done = unsafe {
                match way {
                    "percent" => scroll.SetScrollPercent(50.0, 50.0),
                    _ => scroll.Scroll(more, more),
                }
            };
            on.driver.run_for(Duration::from_millis(50));
            answer.was_given(&on, way);
            assert!(super::table::tests::offset(&on.driver, table) > 0.0);
            assert_eq!(sideways() > 0.0, !answer.comes(), "{way}, {answer:?}");
            assert_eq!(done.is_err(), answer.comes(), "{way}, {answer:?}: {done:?}");
        }
    }
}

/// The wheel over a table or a grid behind a dialog scrolls nothing in another
/// window that lies behind that one.
#[test]
fn the_wheel_scrolls_nothing_in_the_window_behind() {
    let _serial = serial();
    for kind in [WidgetKind::Table, WidgetKind::CellGrid] {
        let handles = [CellGridHandle::new(), CellGridHandle::new()];
        let come: Rc<Cell<bool>> = Rc::default();
        let window = |title: &str, n: usize| {
            let (handle, comes) = (handles[n].clone(), come.clone());
            let content = move || -> View {
                let comes = comes.clone();
                interval(10, move || {
                    if n == 0 && comes.take() {
                        notice();
                    }
                })
                .detach();
                match kind {
                    WidgetKind::Table => Table::new(|| (0..200u32).collect(), |i: &u32| *i)
                        .label("Rows")
                        .column(TableColumn::new("name", "Name", |i: &u32| {
                            TableCell::text(format!("Row {i}"))
                        }))
                        .into(),
                    _ => CellGrid::new(&handle)
                        .size(GridSize::Fixed {
                            columns: 40,
                            rows: 20,
                        })
                        .into(),
                }
            };
            Window::new(title, content).size(300.0, 200.0)
        };
        let app = App::new()
            .window(window("Front", 0))
            .window(window("Rear", 1));
        let mut driver = start(app);
        if kind == WidgetKind::CellGrid {
            for handle in &handles {
                let mut line = 0;
                handle.update(|f| super::cell_grid::tests::write_lines(f, &mut line, 300));
            }
        }
        let [front, rear] = [W, WindowId(2)].map(|w| driver.window_hwnd(w).unwrap());
        let mut place = RECT::default();
        // SAFETY: plain calls on live windows of this thread.
        unsafe {
            GetWindowRect(front, &mut place).unwrap();
            let keep = SWP_NOZORDER | SWP_NOACTIVATE;
            let (w, h) = (place.right - place.left, place.bottom - place.top);
            SetWindowPos(rear, None, place.left, place.top, w, h, keep).unwrap();
        }
        bring_to_front(front);
        driver.run_for(Duration::from_millis(100));
        let shared = driver.session().shared.clone();
        let ids = [0, 1].map(|n| nth(&driver, kind, n));
        let window_of = |id: WidgetId| shared.state.borrow().widgets[&id.0].window;
        let of = |w: WindowId| ids.into_iter().find(|id| window_of(*id) == w).unwrap();
        let places = || {
            [of(W), of(WindowId(2))].map(|id| match kind {
                WidgetKind::Table => {
                    super::table::read(&shared, id, |t| t.state.offset().to_string())
                }
                _ => super::cell_grid::read(&shared, id, |g| g.value.to_string()),
            })
        };
        // Beside the dialog, which is in the middle.
        let mut body = RECT::default();
        // SAFETY: a plain query of a live window.
        unsafe { GetWindowRect(driver.hwnd(of(W)).unwrap(), &mut body) }.unwrap();
        let to = at(body.left + 20, body.bottom - 20);
        // Up and down by unlike amounts: from either end one of them moves it.
        let wheel = || {
            send(front, WM_MOUSEWHEEL, 240 << 16, to);
            send(front, WM_MOUSEWHEEL, (-120i16 as u16 as usize) << 16, to);
        };
        let before = places();
        wheel();
        let after = places();
        assert_ne!(after[0], before[0], "{kind:?}: the front one scrolls");
        assert_eq!(after[1], before[1], "{kind:?}: the rear one does not");
        come.set(true);
        super::tests_drawn_menus::until(&mut driver, "a dialog", |driver| {
            !driver.session().shared.state.borrow().modals.is_empty()
        });
        let before = places();
        wheel();
        assert_eq!(places(), before, "{kind:?}: behind the dialog");
    }
}

/// Another program moves a slider's thumb in the middle of a change: it moves,
/// whichever half is being changed, and the app hears nothing.
#[test]
fn a_thumb_moves_the_same_in_a_change_of_either_half() {
    let _serial = serial();
    let mut on = midway(|| {
        let slider = Slider::new(0.0, 10.0).control_style(ControlStyle::Native);
        slider.on_change(|_| {}).into()
    });
    let shared = on.driver.session().shared.clone();
    let slider = nth(&on.driver, WidgetKind::Slider, 0);
    let hwnd = on.driver.hwnd(slider).unwrap();
    let all = super::SLIDER_TICKS as isize;
    for (half, to) in Half::BOTH.into_iter().zip([all, all / 2]) {
        half.changing(&shared, || {
            send(hwnd, TBM_SETPOS, 1, to);
            assert_eq!(send(hwnd, super::TBM_GETPOS, 0, 0), to, "{half:?}");
        });
        on.driver.pump(SETTLE);
        let told = on.driver.take_events();
        let moved = |e: &Event| matches!(e, Event::ValueChanged { .. });
        assert!(!told.iter().any(moved), "{half:?}: {told:?}");
        assert!(on.driver.take_error().is_none(), "{half:?}");
    }
}

/// Neither side calls the other in the middle of a change of its own half: the
/// debug build says so. Two questions are answered at any time.
#[test]
#[cfg(debug_assertions)]
fn a_call_over_the_line_in_a_change_is_found() {
    use std::panic::{catch_unwind, AssertUnwindSafe};
    let _serial = serial();
    let on = midway(|| Button::new("Button").into());
    let shared = on.driver.session().shared.clone();
    let root = on.driver.window_hwnd(W).unwrap();
    let refused = |call: &dyn Fn()| catch_unwind(AssertUnwindSafe(call)).is_err();
    let shell = &shared.shell;
    let to_shell = || {
        shell.is_telling();
    };
    let to_content = || drop(shell.shared.content());
    assert_eq!([refused(&to_shell), refused(&to_content)], [false; 2]);
    for half in Half::BOTH {
        half.changing(&shared, || {
            let its_own = [refused(&to_shell), refused(&to_content)];
            let shells = matches!(half, Half::Shell);
            assert_eq!(its_own, [!shells, shells], "{half:?}");
            assert!(shell.view(W).is_none(), "{half:?}");
            assert_eq!(shell.window_at(root), None, "{half:?}");
        });
    }
    assert!(shell.view(W).is_some());
    assert_eq!(shell.window_at(root), Some(W));
}

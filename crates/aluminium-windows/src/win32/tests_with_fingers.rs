//! A finger on what scrolls: real touches (`InjectTouchInput`) in the middle of it.
//!
//! Every case that puts a finger on the screen is here, and they must come after the cases
//! of native menus. Once the machine has had a finger, an open native menu can leave the
//! keys that a test sends it within milliseconds, in this process and in later ones. What
//! Windows does there is unknown. At a person's pace such a menu took every choice.
//!
//! The test harness knows no order but that of the names, and this module's comes after
//! those of all others that open a window (`tests_`). The cases of native menus call
//! [`no_finger_yet`], which fails with the reason where a finger came first.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use aluminium_core::components::content::{
    BuildRows, Cell, List, ListRow, RowHeight, Table, TableColumn, TableColumnWidth,
};
use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Event, Key, Modifiers, WidgetId, WidgetKind, WindowId};
use aluminium_core::{Pane, SplitView};

use super::drawn_alert::parts_of;
use super::driver::Win32TestDriver;
use super::tests::{nth, screen_rect, serial, start, window, SETTLE};
use super::tests_drawn_alerts::{alive, ask, launch, save, wait};
use super::tests_drawn_menus::{centre, left, move_to, open_menu, shown, to_front};
use crate::alert_layout::Area;

use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::UI::Controls::{EM_GETFIRSTVISIBLELINE, EM_GETSEL, EM_SETSEL};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::Input::Pointer::{
    InitializeTouchInjection, InjectTouchInput, POINTER_FLAGS, POINTER_FLAG_DOWN,
    POINTER_FLAG_INCONTACT, POINTER_FLAG_INRANGE, POINTER_FLAG_UP, POINTER_FLAG_UPDATE,
    POINTER_TOUCH_INFO, TOUCH_FEEDBACK_NONE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, SendMessageW, SetWindowPos, CB_GETDROPPEDSTATE, CB_SHOWDROPDOWN, LB_GETTOPINDEX,
    PT_TOUCH, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, WM_KEYDOWN,
};

/// Whether this process has put a finger on the screen.
static HAD_FINGER: AtomicBool = AtomicBool::new(false);

/// For a case that answers a native menu: it has to come before all fingers.
#[track_caller]
pub(super) fn no_finger_yet() {
    assert!(
        !HAD_FINGER.load(Ordering::SeqCst),
        "a finger came before a case of a native menu: see the top of tests_with_fingers.rs"
    );
}

/// How long a window is up before a finger comes.
const OPEN: Duration = Duration::from_secs(1);

/// The window in front, where there is room on the screen for every pull: a touch beyond
/// its edge is refused. And up for a while: Windows does not always ask a window that has
/// only just opened which pulls it wants, and its finger is the mouse then.
fn in_front(driver: &mut Win32TestDriver) {
    let top = driver.window_hwnd(WindowId(1)).unwrap();
    let how = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
    // SAFETY: a live window of this thread.
    unsafe { SetWindowPos(top, None, 200, 200, 0, 0, how) }.expect("the window moves");
    to_front(driver);
    driver.run_for(OPEN);
}

fn touch(at: POINT, flags: POINTER_FLAGS) -> windows::core::Result<()> {
    let mut contact = POINTER_TOUCH_INFO::default();
    contact.pointerInfo.pointerType = PT_TOUCH;
    contact.pointerInfo.ptPixelLocation = at;
    contact.pointerInfo.pointerFlags = flags;
    // SAFETY: a contact of ours, for the length of the call.
    unsafe { InjectTouchInput(&[contact]) }
}

/// [`stroke`], and what comes of it, with no double click by the next one.
fn finger(driver: &mut Win32TestDriver, from: POINT, by: (i32, i32), steps: i32, swings: bool) {
    stroke(driver, from, by, steps, swings);
    driver.run_for(Duration::from_millis(600));
}

/// A finger goes down at `from` and is let go `by` pixels further, after `steps` frames
/// and, unless it `swings`, a rest.
fn stroke(driver: &mut Win32TestDriver, from: POINT, by: (i32, i32), steps: i32, swings: bool) {
    HAD_FINGER.store(true, Ordering::SeqCst);
    static READY: std::sync::Once = std::sync::Once::new();
    READY.call_once(|| {
        // SAFETY: input on a test machine.
        unsafe { InitializeTouchInjection(1, TOUCH_FEEDBACK_NONE) }.expect("touch injection");
    });
    const FRAME: Duration = Duration::from_millis(16);
    // On a thread of its own: Windows gives a finger up that it does not hear of for a
    // while, which the window's thread may need for a frame.
    let moves = std::thread::spawn(move || {
        let held = POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
        touch(from, POINTER_FLAG_DOWN | held)?;
        let rest = if swings { 0 } else { 8 };
        for step in 1..=steps + rest {
            std::thread::sleep(FRAME);
            let step = step.min(steps);
            let at = POINT {
                x: from.x + by.0 * step / steps,
                y: from.y + by.1 * step / steps,
            };
            touch(at, POINTER_FLAG_UPDATE | held)?;
        }
        touch(
            POINT {
                x: from.x + by.0,
                y: from.y + by.1,
            },
            POINTER_FLAG_UP,
        )
    });
    while !moves.is_finished() {
        driver.pump(FRAME);
    }
    moves.join().unwrap().expect("a touch is injected");
}

fn pull(driver: &mut Win32TestDriver, from: POINT, by: (i32, i32)) {
    finger(driver, from, by, 12, false);
}

fn middle(hwnd: HWND) -> POINT {
    let r = screen_rect(hwnd);
    POINT {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
    }
}

fn tap(driver: &mut Win32TestDriver, at: POINT) {
    pull(driver, at, (0, 0));
}

fn scrolled(driver: &Win32TestDriver, id: WidgetId) -> i32 {
    let st = driver.session().shared.state.borrow();
    st.widgets[&id.0].scroll.as_ref().unwrap().offset_px
}

fn offset(driver: &Win32TestDriver, id: WidgetId) -> f64 {
    super::table::tests::offset(driver, id)
}

fn rows(count: u32) -> Table<u32, u32> {
    Table::new(move || (0..count).collect(), |i: &u32| *i)
        .label("table")
        .column(TableColumn::new("a", "A", |i: &u32| {
            Cell::text(format!("Row {i}"))
        }))
}

/// What scrolls follows a finger that pulls it, and back. What it shows whole does not.
#[test]
fn what_scrolls_follows_a_finger() {
    let _serial = serial();
    let list = |count: u32| {
        List::new(
            move || (0..count).collect(),
            |i: &u32| *i,
            |i| ListRow::new(format!("Row {i}")),
        )
    };
    type Case = (
        &'static str,
        WidgetKind,
        fn(&Win32TestDriver, WidgetId) -> f64,
    );
    let of_scroll = |d: &Win32TestDriver, id| f64::from(scrolled(d, id));
    let cases: [Case; 5] = [
        ("table", WidgetKind::Table, offset),
        ("list", WidgetKind::Table, offset),
        ("composed list", WidgetKind::Scroll, of_scroll),
        ("scroll view", WidgetKind::Scroll, of_scroll),
        ("short table", WidgetKind::Table, offset),
    ];
    for (name, kind, at) in cases {
        let mut driver = start(window(move || match name {
            "table" => rows(200).into(),
            "short table" => rows(3).into(),
            "list" => list(200).build_rows(BuildRows::Visible).into(),
            "composed list" => list(60).into(),
            _ => {
                let line = |i| Text::new(format!("Line {i}"));
                let lines = (0..60).fold(Column::new(), |all, i| all.child(line(i)));
                Scroll::new(lines).into()
            }
        }));
        in_front(&mut driver);
        let id = nth(&driver, kind, 0);
        let from = middle(driver.hwnd(id).unwrap());
        pull(&mut driver, from, (0, -120));
        let down = at(&driver, id);
        if name == "short table" {
            assert_eq!(down, 0.0, "{name}");
            continue;
        }
        // Without the way that it took Windows to see that it is a pull.
        assert!(down >= 60.0, "{name}: {down}");
        pull(&mut driver, from, (0, 40));
        let back = at(&driver, id);
        assert!(back < down, "{name}: {back} after {down}");
    }
}

/// A text area goes by whole lines, and a pull sideways selects in it. So does one down
/// once it has no more lines than it shows.
#[test]
fn a_text_area_follows_a_finger() {
    let _serial = serial();
    let lines = signal(60);
    let mut driver = start(window(move || {
        let text = move || (0..lines.get()).map(|i| format!("Line {i} has words\n"));
        TextArea::new().text(move || text().collect()).into()
    }));
    in_front(&mut driver);
    let id = nth(&driver, WidgetKind::TextArea, 0);
    let hwnd = driver.hwnd(id).unwrap();
    // SAFETY: plain queries of a live window.
    let ask = |msg| unsafe { SendMessageW(hwnd, msg, None, None) }.0;
    let r = screen_rect(hwnd);
    let from = POINT {
        x: r.left + 30,
        y: middle(hwnd).y,
    };
    pull(&mut driver, from, (0, -120));
    let down = ask(EM_GETFIRSTVISIBLELINE);
    assert!(down >= 3, "{down}");
    pull(&mut driver, from, (0, 50));
    assert!(ask(EM_GETFIRSTVISIBLELINE) < down);
    let top = ask(EM_GETFIRSTVISIBLELINE);
    pull(&mut driver, from, (60, 0));
    let chosen = ask(EM_GETSEL);
    assert!((chosen >> 16) & 0xffff > chosen & 0xffff, "{chosen:x}");
    assert_eq!(ask(EM_GETFIRSTVISIBLELINE), top);

    driver.core().handle().setter(&lines).set(2);
    driver.pump(Duration::from_millis(200));
    let from = POINT {
        y: r.top + 12,
        ..from
    };
    pull(&mut driver, from, (0, 24));
    let chosen = ask(EM_GETSEL);
    assert!((chosen >> 16) & 0xffff > chosen & 0xffff, "{chosen:x}");
    assert!(driver.take_error().is_none());
}

/// A page scrolls from a text area in it that shows all its lines, and a pull sideways
/// selects in that, also in a table that goes sideways.
#[test]
fn a_page_scrolls_from_a_text_area_that_shows_all_its_lines() {
    let _serial = serial();
    let area = || TextArea::new().text(|| "Some words".to_string());
    for name in ["scroll view", "table"] {
        let mut driver = start(window(move || match name {
            "table" => rows(100)
                .row_height(RowHeight::Fixed(90.0.into()))
                .column(TableColumn::new("b", "B", move |_: &u32| Cell::view(area)))
                .column(
                    TableColumn::new("far", "Far", |_: &u32| Cell::text("x"))
                        .width(TableColumnWidth::Fixed(900.0.into())),
                )
                .into(),
            _ => Scroll::new((0..20).fold(Column::new(), |all, _| all.child(area()))).into(),
        }));
        in_front(&mut driver);
        let table = |d: &Win32TestDriver| nth(d, WidgetKind::Table, 0);
        let moved = |d: &Win32TestDriver| match name {
            "table" => offset(d, table(d)),
            _ => f64::from(scrolled(d, nth(d, WidgetKind::Scroll, 0))),
        };
        let hwnd = driver.hwnd(nth(&driver, WidgetKind::TextArea, 1)).unwrap();
        let r = screen_rect(hwnd);
        let from = POINT {
            x: r.left + 14,
            y: r.top + 14,
        };
        pull(&mut driver, from, (50, 0));
        // SAFETY: a plain query of a live window.
        let chosen = unsafe { SendMessageW(hwnd, EM_GETSEL, None, None) }.0;
        assert!(
            (chosen >> 16) & 0xffff > chosen & 0xffff,
            "{name}: {chosen:x}"
        );
        assert_eq!(moved(&driver), 0.0, "{name}");
        if name == "table" {
            assert_eq!(super::table::tests::sideways(&driver, table(&driver)), 0.0);
        }
        pull(&mut driver, from, (0, -90));
        let down = moved(&driver);
        assert!(down >= 30.0, "{name}: {down}");
        assert!(driver.take_error().is_none());
    }
}

/// Where a finger that goes straight down scrolls the page, the text area can still be
/// selected in: a word by a double tap, and from line to line by the mouse and the keys.
#[test]
fn a_text_area_in_a_page_is_still_selected_in() {
    let _serial = serial();
    let area = || TextArea::new().text(|| "One two\nThree four".to_string());
    let mut driver = start(window(move || {
        Scroll::new((0..20).fold(Column::new(), |all, _| all.child(area()))).into()
    }));
    in_front(&mut driver);
    let scroll = nth(&driver, WidgetKind::Scroll, 0);
    let hwnd = driver.hwnd(nth(&driver, WidgetKind::TextArea, 0)).unwrap();
    // SAFETY: a plain query of a live window.
    let chosen = || unsafe { SendMessageW(hwnd, EM_GETSEL, None, None) }.0;
    let ends = |chosen: isize| (chosen & 0xffff, (chosen >> 16) & 0xffff);
    let r = screen_rect(hwnd);
    let at = POINT {
        x: r.left + 20,
        y: r.top + 14,
    };
    for _ in 0..2 {
        stroke(&mut driver, at, (0, 0), 3, true);
    }
    driver.run_for(Duration::from_millis(600));
    let (from, to) = ends(chosen());
    assert!(from == 0 && (3..=4).contains(&to), "a word: {from} to {to}");

    // To the second line, which begins at 8 (or 9, with a carriage return).
    move_to(&mut driver, (at.x, at.y));
    left(&mut driver, true);
    move_to(&mut driver, (at.x + 20, at.y + 20));
    left(&mut driver, false);
    let (from, to) = ends(chosen());
    assert!(from < 7 && to > 9, "the mouse: {from} to {to}");

    // SAFETY: a message to a live window of this thread.
    unsafe { SendMessageW(hwnd, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(0))) };
    driver
        .key_press(WindowId(1), Key::ArrowDown, Modifiers::SHIFT)
        .unwrap();
    driver.pump(SETTLE);
    let (from, to) = ends(chosen());
    assert!(from == 0 && to >= 8, "the keys: {from} to {to}");
    assert_eq!(scrolled(&driver, scroll), 0);
    assert!(driver.take_error().is_none());
}

/// A table whose rows have a button, a field and a slider each.
fn controls() -> App {
    window(|| {
        rows(100)
            .column(TableColumn::new("b", "B", |i: &u32| {
                let i = *i;
                Cell::view(move || Button::new(format!("do {i}")))
            }))
            .column(TableColumn::new("c", "C", |_: &u32| {
                Cell::view(TextInput::new)
            }))
            .column(TableColumn::new("d", "D", |_: &u32| {
                Cell::view(|| Slider::new(0.0, 100.0))
            }))
            .selection(signal(None::<u32>))
            .into()
    })
}

/// A pull from a row or from a control in it scrolls the table and presses nothing. A
/// tap is a click. A slider keeps the finger.
#[test]
fn a_pull_scrolls_a_table_and_presses_nothing() {
    let _serial = serial();
    let mut driver = start(controls());
    in_front(&mut driver);
    let table = nth(&driver, WidgetKind::Table, 0);
    let on = |d: &Win32TestDriver, kind| middle(d.hwnd(nth(d, kind, 3)).unwrap());
    let button = on(&driver, WidgetKind::Button);
    let row = POINT {
        x: screen_rect(driver.hwnd(table).unwrap()).left + 20,
        y: button.y,
    };
    let field = on(&driver, WidgetKind::TextInput);
    for (name, from) in [("row", row), ("button", button), ("field", field)] {
        driver.scroll_table(table, 0).unwrap();
        driver.take_events();
        pull(&mut driver, from, (0, -90));
        let to = offset(&driver, table);
        let told = driver.take_events();
        let pressed = told.iter().any(|event| {
            use Event::{Clicked, FocusChanged, RowSelectionChanged, RowsActivated};
            matches!(
                event,
                Clicked { .. }
                    | FocusChanged { .. }
                    | RowsActivated { .. }
                    | RowSelectionChanged { .. }
            )
        });
        assert!(to >= 30.0, "{name}: {to}");
        assert!(!pressed, "{name}: {told:?}");
    }

    driver.scroll_table(table, 0).unwrap();
    driver.take_events();
    tap(&mut driver, button);
    let told = driver.take_events();
    let clicks = told.iter().filter(|e| matches!(e, Event::Clicked { .. }));
    assert_eq!(clicks.count(), 1, "{told:?}");
    tap(&mut driver, row);
    assert_eq!(driver.table_selection(table).unwrap().lead, Some(3));
    assert_eq!(offset(&driver, table), 0.0);

    let slider = on(&driver, WidgetKind::Slider);
    driver.take_events();
    pull(&mut driver, slider, (0, -90));
    assert_eq!(offset(&driver, table), 0.0, "a slider keeps the finger");
    driver.take_events();
    pull(&mut driver, slider, (30, 0));
    let told = driver.take_events();
    let slid = |e: &Event| matches!(e, Event::ValueChanged { .. });
    assert!(told.iter().any(slid), "{told:?}");
    assert!(driver.take_error().is_none());
}

/// It goes on after a finger that was quick.
#[test]
fn a_table_swings_on_after_the_finger() {
    let _serial = serial();
    let mut driver = start(window(|| rows(500).into()));
    in_front(&mut driver);
    let table = nth(&driver, WidgetKind::Table, 0);
    let from = middle(driver.hwnd(table).unwrap());
    finger(&mut driver, from, (0, -120), 5, true);
    driver.run_for(Duration::from_millis(1500));
    let to = offset(&driver, table);
    assert!(to > 160.0, "{to}");
}

/// What the surfaces of the app heard since the last call.
fn heard(driver: &mut Win32TestDriver) -> Vec<PointerPhase> {
    let of = |event| match event {
        Event::Pointer(event) => Some(event.phase),
        _ => None,
    };
    driver.take_events().into_iter().filter_map(of).collect()
}

/// A drag from `from` has the finger of the surface there: one `Down`, one `Up`, and
/// moves between them.
fn check_drag(driver: &mut Win32TestDriver, from: POINT, by: (i32, i32), name: &str) {
    heard(driver);
    pull(driver, from, by);
    let heard = heard(driver);
    let count = |phase| heard.iter().filter(|p| **p == phase).count();
    use PointerPhase::{Down, Move, Up};
    assert_eq!([count(Down), count(Up)], [1, 1], "{name}: {heard:?}");
    assert!(count(Move) > 0, "{name}: {heard:?}");
}

fn drag_surface() -> Surface {
    let inner = Text::new("drag").width(150.0);
    Surface::new().child(inner).on_pointer(|_| {})
}

/// What hears of presses in a row of a table or in a scroll view hears none of a pull
/// that scrolls, and all of a swipe across, which nothing scrolls by: each `Down` has one
/// end.
#[test]
fn a_surface_hears_of_a_pull_that_does_not_scroll() {
    let _serial = serial();
    for name in ["table", "scroll view"] {
        let mut driver = start(window(move || match name {
            "table" => rows(100)
                .column(TableColumn::new("b", "B", |_: &u32| {
                    Cell::view(drag_surface)
                }))
                .into(),
            _ => {
                Scroll::new((0..60).fold(Column::new(), |all, _| all.child(drag_surface()))).into()
            }
        }));
        in_front(&mut driver);
        let moved = |d: &Win32TestDriver| match name {
            "table" => offset(d, nth(d, WidgetKind::Table, 0)),
            _ => f64::from(scrolled(d, nth(d, WidgetKind::Scroll, 0))),
        };
        let surface = nth(&driver, WidgetKind::Surface, 3);
        let from = middle(driver.hwnd(surface).unwrap());
        check_drag(&mut driver, from, (40, 0), name);
        assert_eq!(moved(&driver), 0.0, "{name}");
        pull(&mut driver, from, (0, -90));
        assert_eq!(heard(&mut driver), [], "{name}");
        assert!(moved(&driver) >= 30.0, "{name}");
    }
}

/// What a window was asked for one finger does not stay for the next: after a pull of the
/// rows their scroll indicator still has the finger, as it has without one.
#[test]
fn a_scroll_indicator_keeps_the_finger_after_a_pull() {
    let _serial = serial();
    for pulled in [false, true] {
        let mut driver = start(window(|| rows(200).into()));
        in_front(&mut driver);
        let table = nth(&driver, WidgetKind::Table, 0);
        let (body, _) = super::table::tests::rows_window(&driver, table);
        if pulled {
            let from = middle(body);
            pull(&mut driver, from, (0, -90));
            let to = offset(&driver, table);
            assert!(to >= 30.0, "{to}");
            driver.scroll_table(table, 0).unwrap();
        }
        let r = screen_rect(body);
        let bar = POINT {
            x: r.right - 6,
            y: r.top + 12,
        };
        pull(&mut driver, bar, (0, 60));
        // The bar goes a page or more for what the finger goes: no pull does.
        let to = offset(&driver, table);
        assert!(to >= 300.0, "pulled before: {pulled}, {to}");
    }
}

/// A table that had more rows than it shows, and has not now, leaves the finger to what
/// is under it.
#[test]
fn a_table_that_got_short_leaves_the_finger() {
    let _serial = serial();
    let count = signal(100_u32);
    let mut driver = start(window(move || {
        Table::new(move || (0..count.get()).collect(), |i: &u32| *i)
            .column(TableColumn::new("b", "B", |_: &u32| {
                Cell::view(drag_surface)
            }))
            .into()
    }));
    in_front(&mut driver);
    let table = nth(&driver, WidgetKind::Table, 0);
    let from = middle(driver.hwnd(nth(&driver, WidgetKind::Surface, 1)).unwrap());
    pull(&mut driver, from, (0, -40));
    assert!(offset(&driver, table) > 0.0);
    driver.core().handle().setter(&count).set(3);
    driver.pump(Duration::from_millis(200));
    assert_eq!(offset(&driver, table), 0.0);
    check_drag(&mut driver, from, (0, 40), "down");
    assert_eq!(offset(&driver, table), 0.0);
}

/// Columns wider than the table follow a finger sideways.
#[test]
fn a_finger_pulls_wide_columns_sideways() {
    let _serial = serial();
    let mut driver = start(window(|| {
        let far = TableColumn::new("far", "Far", |_: &u32| Cell::text("x"));
        rows(3)
            .column(far.width(TableColumnWidth::Fixed(900.0.into())))
            .into()
    }));
    in_front(&mut driver);
    let table = nth(&driver, WidgetKind::Table, 0);
    let from = middle(driver.hwnd(table).unwrap());
    pull(&mut driver, from, (-120, 0));
    let to = super::table::tests::sideways(&driver, table);
    assert!(to >= 60.0, "{to}");
}

/// A finger scrolls it, and a pull chooses nothing and leaves it open. A tap chooses.
#[test]
fn a_finger_scrolls_a_menu_taller_than_the_screen() {
    let _serial = serial();
    let log = Rc::new(RefCell::new(Vec::<String>::new()));
    let l = log.clone();
    let mut driver = start(window(move || {
        let l = l.clone();
        Surface::new()
            .padding(8.0)
            .child(Text::new("row"))
            .context_menu(move || {
                (0..100).fold(Menu::new(""), |menu, i| {
                    let l = l.clone();
                    menu.item(MenuItem::new(format!("Item {i}"), move || {
                        l.borrow_mut().push(i.to_string())
                    }))
                })
            })
            .into()
    }));
    to_front(&mut driver);
    open_menu(&mut driver);
    let (x, y) = centre(shown(&driver)[0].area);
    let at = POINT { x, y };
    driver.run_for(OPEN);
    pull(&mut driver, at, (0, -120));
    let menu = shown(&driver).first().cloned().expect("it is still open");
    assert!(menu.scroll >= 60, "{menu:?}");
    assert!(log.borrow().is_empty());
    let under = |(_, r): &&(String, Area)| y >= r.y && y < r.bottom();
    let (item, _) = menu.rows.iter().find(under).expect("an item").clone();
    tap(&mut driver, at);
    assert!(shown(&driver).is_empty());
    assert_eq!(*log.borrow(), [item.trim_start_matches("Item ")]);
}

/// An alert drawn in a window too short for it scrolls, and nothing is pressed.
#[test]
fn a_finger_scrolls_an_alert_in_a_short_window() {
    let _serial = serial();
    let (mut driver, answers, _) = launch(WindowAppearance::Light);
    driver.resize_window(WindowId(1), 320.0, 180.0).unwrap();
    driver.pump(SETTLE);
    let long = save()
        .message("Your changes will be lost if you don't save them. ".repeat(3))
        .suppression(AlertSuppression::new("Don't ask again"));
    let popup = ask(&mut driver, long).expect("drawn");
    let shared = driver.session().shared.clone();
    let (layout, parts) = parts_of(&shared, popup).unwrap();
    assert!(layout.overflow > 0, "{layout:?}");
    driver.run_for(OPEN);
    pull(&mut driver, middle(parts[1]), (0, -60));
    let (pulled, _) = parts_of(&shared, popup).unwrap();
    assert!(pulled.title.y < layout.title.y, "{pulled:?}");
    assert!(alive(popup));
    assert!(answers.borrow().is_empty());
    driver.respond_to_next_alert(Some(2));
    wait(&mut driver, &answers, 1);
}

/// What an open `Select` shows: the first choice in view, and whether it is open still.
fn choices(combo: HWND) -> (isize, bool) {
    let list = super::select_list::of(combo).expect("a list");
    // SAFETY: plain queries of live windows.
    unsafe {
        let top = SendMessageW(list, LB_GETTOPINDEX, None, None).0;
        let open = SendMessageW(combo, CB_GETDROPPEDSTATE, None, None).0 != 0;
        (top, open)
    }
}

/// A window in front with a `Select` of `count` choices, and what is chosen in it.
fn select(count: u32) -> (Win32TestDriver, HWND, Rc<RefCell<Vec<usize>>>) {
    let chosen = Rc::new(RefCell::new(Vec::new()));
    let c = chosen.clone();
    let mut driver = start(window(move || {
        let c = c.clone();
        let names: Vec<_> = (0..count).map(|i| format!("Choice {i}")).collect();
        Select::new(names)
            .on_select(move |i| c.borrow_mut().push(i))
            .into()
    }));
    in_front(&mut driver);
    let combo = driver.hwnd(nth(&driver, WidgetKind::Select, 0)).unwrap();
    (driver, combo, chosen)
}

/// Open the choices, and the middle of them.
fn open_choices(driver: &mut Win32TestDriver, combo: HWND) -> POINT {
    // SAFETY: a message to a live window of this thread.
    unsafe { SendMessageW(combo, CB_SHOWDROPDOWN, Some(WPARAM(1)), None) };
    driver.run_for(OPEN);
    assert!(choices(combo).1);
    middle(super::select_list::of(combo).unwrap())
}

/// `at`, or a place beside it where the mouse pointer is not. Once a finger was there
/// Windows keeps a small window of its own over the pointer, which would take the next one.
fn beside_pointer(at: POINT) -> POINT {
    let mut pointer = POINT::default();
    // SAFETY: a plain query.
    unsafe { GetCursorPos(&mut pointer) }.expect("a pointer");
    let near = (at.x - pointer.x).abs() < 20 && (at.y - pointer.y).abs() < 20;
    let x = at.x + if near { 40 } else { 0 };
    POINT { x, ..at }
}

/// A pull scrolls the open choices of a `Select` both ways and chooses nothing. A tap
/// chooses what is under it.
#[test]
fn a_finger_scrolls_the_choices_of_a_select() {
    let _serial = serial();
    let (mut driver, combo, chosen) = select(200);
    let at = open_choices(&mut driver, combo);
    pull(&mut driver, at, (0, -120));
    let (up, open) = choices(combo);
    assert!(up >= 3 && open, "{up} {open}");
    pull(&mut driver, at, (0, 60));
    let (down, open) = choices(combo);
    assert!((1..up).contains(&down) && open, "{up} {down} {open}");
    assert!(chosen.borrow().is_empty(), "{chosen:?}");
    tap(&mut driver, at);
    let (top, open) = choices(combo);
    let chosen = chosen.borrow();
    assert!(!open && chosen.len() == 1, "{chosen:?}");
    assert!(chosen[0] as isize > top, "{chosen:?} {top}");
}

/// Choices that are all in view leave the finger to Windows, which takes it for the mouse:
/// it chooses where it lifts.
#[test]
fn a_finger_on_a_short_select_chooses_where_it_lifts() {
    let _serial = serial();
    let (mut driver, combo, chosen) = select(8);
    let at = open_choices(&mut driver, combo);
    let list = screen_rect(super::select_list::of(combo).unwrap());
    let choice = (list.bottom - list.top) / 8;
    pull(&mut driver, at, (0, -2 * choice));
    assert!(!choices(combo).1);
    let chosen = chosen.borrow();
    assert!(matches!(chosen[..], [1..=3]), "{chosen:?}");
}

/// The choices swing on after a finger that was quick. One that lands ends that, and its
/// tap chooses nothing. A pull scrolls on from there.
#[test]
fn a_finger_ends_the_swing_of_a_selects_choices() {
    let _serial = serial();
    let (mut driver, combo, chosen) = select(400);
    let at = open_choices(&mut driver, combo);
    finger(&mut driver, at, (0, -120), 5, true);
    let (free, _) = choices(combo);
    assert!(free >= 10, "{free}");
    // Above where the swing is: the choices would go back if it counted for that.
    let above = POINT {
        y: at.y - 200,
        ..at
    };
    for (lands, by, steps) in [("taps", 0, 3), ("pulls", -60, 12)] {
        stroke(&mut driver, at, (0, -120), 5, true);
        let (before, _) = choices(combo);
        stroke(&mut driver, beside_pointer(above), (0, by), steps, by == 0);
        let (ended, open) = choices(combo);
        assert!(ended >= before && open, "{lands}: {before} {ended} {open}");
        driver.run_for(Duration::from_millis(600));
        let (now, open) = choices(combo);
        assert!(now == ended && open, "{lands}: {ended} {now} {open}");
        assert!(chosen.borrow().is_empty(), "{lands}: {chosen:?}");
        if by != 0 {
            assert!(now > before, "{before} {now}");
        }
    }
    tap(&mut driver, at);
    assert!(!choices(combo).1);
    assert_eq!(chosen.borrow().len(), 1);
}

/// Choices that close while they swing are still where they open again, and a tap chooses:
/// it ends no swing.
#[test]
fn a_select_closed_in_a_swing_opens_without_it() {
    let _serial = serial();
    let (mut driver, combo, chosen) = select(400);
    let at = open_choices(&mut driver, combo);
    stroke(&mut driver, at, (0, -120), 5, true);
    assert!(choices(combo).1);
    let escape = Some(WPARAM(VK_ESCAPE.0.into()));
    // SAFETY: messages to a live window of this thread.
    unsafe {
        SendMessageW(combo, WM_KEYDOWN, escape, None);
        assert!(!choices(combo).1);
        SendMessageW(combo, CB_SHOWDROPDOWN, Some(WPARAM(1)), None);
    }
    let opened = choices(combo);
    driver.run_for(OPEN);
    assert_eq!(choices(combo), opened);
    assert!(chosen.borrow().is_empty(), "{chosen:?}");
    tap(&mut driver, at);
    assert_eq!((choices(combo).1, chosen.borrow().len()), (false, 1));
}

/// A drawn menu that closes while it swings leaves nothing of that to the next popup: a
/// tap in the choices of a `Select` chooses.
#[test]
fn a_menu_closed_in_a_swing_leaves_the_next_tap() {
    let _serial = serial();
    let chosen = Rc::new(RefCell::new(Vec::new()));
    let c = chosen.clone();
    let mut driver = start(window(move || {
        let c = c.clone();
        let names: Vec<_> = (0..200).map(|i| format!("Choice {i}")).collect();
        let items = || {
            (0..100).fold(Menu::new(""), |menu, i| {
                menu.item(MenuItem::new(format!("Item {i}"), || {}))
            })
        };
        Column::new()
            .child(
                Surface::new()
                    .padding(8.0)
                    .child(Text::new("row"))
                    .context_menu(items),
            )
            .child(Select::new(names).on_select(move |i| c.borrow_mut().push(i)))
            .into()
    }));
    in_front(&mut driver);
    open_menu(&mut driver);
    let (x, y) = centre(shown(&driver)[0].area);
    driver.run_for(OPEN);
    stroke(&mut driver, POINT { x, y }, (0, -120), 5, true);
    assert!(shown(&driver)[0].scroll > 0);
    super::tests_drawn_menus::tap(&mut driver, VK_ESCAPE);
    assert!(shown(&driver).is_empty());
    let combo = driver.hwnd(nth(&driver, WidgetKind::Select, 0)).unwrap();
    let at = open_choices(&mut driver, combo);
    tap(&mut driver, at);
    assert_eq!((choices(combo).1, chosen.borrow().len()), (false, 1));
}

/// A finger that lands while a table swings ends that, and the table stays where it is.
/// Its own pull scrolls on from there.
#[test]
fn a_finger_ends_the_swing_of_a_table() {
    let _serial = serial();
    let mut driver = start(window(|| rows(2000).into()));
    in_front(&mut driver);
    let table = nth(&driver, WidgetKind::Table, 0);
    let (body, _) = super::table::tests::rows_window(&driver, table);
    let r = screen_rect(body);
    let x = middle(body).x;
    let low = POINT {
        x,
        y: r.bottom - 12,
    };
    let high = POINT { x, y: r.top + 12 };
    for (lands, from, by, steps) in [("taps", high, 0, 3), ("pulls", low, -90, 12)] {
        let swing = (high.y + 30 - low.y).max(-120);
        stroke(&mut driver, low, (0, swing), 5, true);
        let before = offset(&driver, table);
        stroke(&mut driver, beside_pointer(from), (0, by), steps, by == 0);
        let ended = offset(&driver, table);
        assert!(ended >= before, "{lands}: {before} {ended}");
        driver.run_for(Duration::from_millis(600));
        let now = offset(&driver, table);
        assert_eq!(now, ended, "{lands}");
        if by != 0 {
            assert!(now >= before + 30.0, "{before} {now}");
        }
    }
}

/// A finger drags the divider of a split view, beside a pane that scrolls, just pulled or
/// not, and also where the page round it scrolls: the pane follows it, and nothing
/// scrolls.
#[test]
fn a_finger_drags_a_divider() {
    let _serial = serial();
    for in_page in [false, true] {
        let sizes = Rc::new(RefCell::new(Vec::<f32>::new()));
        let told = sizes.clone();
        let mut driver = start(window(move || {
            let told = told.clone();
            let rows = (0..60).map(|n| Text::new(format!("row {n}")));
            let rows = rows.fold(Column::new(), |all, row| all.child(row));
            let split = SplitView::new()
                .pane(Pane::new(Scroll::new(rows)).size(200.0))
                .pane(Pane::new(Text::new("content")))
                .on_change(move |change| told.borrow_mut().push(change.sizes[0]));
            let split = Column::new().height(200.0).child(split);
            match in_page {
                true => {
                    let below = Text::new("below").height(900.0);
                    Scroll::new(Column::new().child(split).child(below)).into()
                }
                false => split.into(),
            }
        }));
        in_front(&mut driver);
        let pane = nth(&driver, WidgetKind::Scroll, usize::from(in_page));
        let view = driver.hwnd(pane).unwrap();
        // On the line, which is next to the pane.
        let line = |view| POINT {
            x: screen_rect(view).right + 1,
            y: middle(view).y,
        };
        let tops = |driver: &Win32TestDriver| -> Vec<i32> {
            let all = (0..=usize::from(in_page)).map(|n| nth(driver, WidgetKind::Scroll, n));
            all.map(|id| scrolled(driver, id)).collect()
        };
        for pulled in [false, true] {
            if pulled {
                let from = middle(view);
                pull(&mut driver, from, (0, -60));
                assert!(scrolled(&driver, pane) >= 20);
            }
            let what = format!("in a page: {in_page}, pulled before: {pulled}");
            let (before, width) = (tops(&driver), screen_rect(view));
            let size = sizes.borrow().last().copied().unwrap_or(200.0);
            let from = line(view);
            pull(&mut driver, from, (60, 0));
            let wider = screen_rect(view).right - width.right;
            assert!((55..=65).contains(&wider), "{what}: {wider}");
            let last = sizes.borrow().last().copied().expect("a change");
            assert!(last > size, "{what}: {size} {last}");
            assert_eq!(tops(&driver), before, "{what}");
        }
    }
}

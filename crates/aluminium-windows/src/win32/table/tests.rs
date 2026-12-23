//! Native tests of the drawn table (W6-F): input through the platform's
//! message delivery, readbacks from what the table holds and drew, and UI
//! Automation as a client sees it.

use std::time::{Duration, Instant};

use aluminium_core::components::content::{BuildRows, Cell, Table, TableColumn};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Event, Key, Modifiers, RowRange, WidgetId, WidgetKind, WindowId};

use super::super::driver::Win32TestDriver;
use super::super::tests::{native, nth, serial, start, SETTLE};

const W: WindowId = WindowId(1);

/// `count` rows titled "Machine <i>", with a CPU column.
fn machines(count: u32, multiple: bool) -> App {
    App::new().window(
        Window::new("Machines", move || {
            let mut table = Table::new(move || (0..count).collect(), |i: &u32| *i)
                .label("Machines")
                .column(TableColumn::new("name", "Name", |i: &u32| {
                    Cell::text(format!("Machine {i}"))
                }))
                .column(TableColumn::new("cpu", "CPU", |i: &u32| {
                    Cell::number(format!("{}%", i % 100))
                }))
                .disabled(|i: &u32| *i == 2);
            if multiple {
                table = table.multi_selection(signal(Vec::<u32>::new()));
            }
            table.into()
        })
        .size(420.0, 400.0),
    )
}

fn table_of(driver: &Win32TestDriver) -> WidgetId {
    nth(driver, WidgetKind::Table, 0)
}

fn pump_until(
    driver: &mut Win32TestDriver,
    max: Duration,
    done: impl Fn(&Win32TestDriver) -> bool,
) -> bool {
    let deadline = Instant::now() + max;
    while Instant::now() < deadline {
        if done(driver) {
            return true;
        }
        driver.pump(Duration::from_millis(20));
    }
    done(driver)
}

/// Every frame drawn since the last call holds the rows it shows, each the
/// right one: no placeholder (§2.1 guarantees the rows in view arrive in
/// the reply to `RowsVisible`, before the paint) and no wrong row.
fn assert_frames_whole(driver: &mut Win32TestDriver, id: WidgetId) -> usize {
    let frames = driver.presented(id).expect("presented");
    for frame in &frames {
        for row in &frame.rows {
            assert!(
                row.id.is_some(),
                "a placeholder for row {} drawn",
                row.index
            );
            assert_eq!(
                row.title,
                format!("Machine {}", row.index),
                "a wrong row drawn"
            );
        }
    }
    frames.len()
}

/// Mount and scroll at 1,000, 100,000 and 1,000,000 rows: each mounts in
/// bounded time with only the rows in view built, scrolls to its middle,
/// and draws no placeholder over the first mount. The times are printed
/// for the PR (reported, never gated on).
#[test]
fn a_table_mounts_and_scrolls_at_every_size() {
    let _serial = serial();
    for count in [1_000u32, 100_000, 1_000_000] {
        let started = Instant::now();
        let mut driver = Win32TestDriver::new(native(machines(count, false))).expect("start");
        let id = loop {
            if let Some(id) = driver.widgets().into_iter().find(|w| {
                driver
                    .snapshot(*w)
                    .is_some_and(|s| s.kind == WidgetKind::Table)
            }) {
                break id;
            }
            driver.pump(Duration::from_millis(5));
            assert!(started.elapsed() < Duration::from_secs(60), "no table");
        };
        assert!(pump_until(&mut driver, Duration::from_secs(60), |d| {
            d.table_rows_in_view(id)
                .is_ok_and(|r| r.first() == Some(&0))
                && d.table_rows(id).is_ok_and(|r| !r.is_empty())
        }));
        let mount = started.elapsed();
        driver.pump(SETTLE);
        assert_frames_whole(&mut driver, id);
        let held = driver.table_rows(id).unwrap().len();
        assert!(held < 200, "{held} rows held of {count}");
        let started = Instant::now();
        driver.scroll_table(id, count / 2).expect("scroll");
        let scroll = started.elapsed();
        assert_eq!(
            driver.table_rows_in_view(id).unwrap().first(),
            Some(&(count / 2))
        );
        driver.pump(SETTLE);
        assert_frames_whole(&mut driver, id);
        let times = driver.frame_times().unwrap();
        let worst = times.iter().map(|t| t.presented).max();
        println!(
            "table timing: {count} rows: mount {:.1} ms, scroll to row {} {:.1} ms, \
             {} frames, slowest frame {:.2} ms",
            mount.as_secs_f64() * 1000.0,
            count / 2,
            scroll.as_secs_f64() * 1000.0,
            times.len(),
            worst.unwrap_or_default().as_secs_f64() * 1000.0,
        );
        assert!(driver.take_error().is_none());
    }
}

/// A scripted fling through 100,000 rows, a wheel message at a time with
/// no settling between them: every frame drawn on the way holds its rows,
/// each the right one.
#[test]
fn a_fling_through_100_000_rows_draws_no_placeholder_and_no_wrong_row() {
    let _serial = serial();
    let mut driver = start(machines(100_000, false));
    let id = table_of(&driver);
    driver.presented(id).unwrap();
    let mut frames = 0;
    let mut top = 0;
    while top < 99_000 {
        top += 1_250;
        driver.scroll_table(id, top).expect("scroll");
        frames += assert_frames_whole(&mut driver, id);
    }
    assert!(frames > 10, "only {frames} frames drawn");
    let misses = super::read(&driver.session().shared, id, |t| t.state.misses).unwrap();
    assert_eq!(misses, 0);
    assert!(driver.take_error().is_none());
}

/// Shift-click extends from the anchor; Ctrl-click adds a row apart and
/// moves the anchor; Ctrl-Space toggles the lead row.
#[test]
fn shift_click_extends_from_the_anchor_and_ctrl_space_toggles_the_lead() {
    let _serial = serial();
    let mut driver = start(machines(50, true));
    let id = table_of(&driver);
    let sel = |d: &Win32TestDriver| {
        let s = d.table_selection(id).unwrap();
        (s.ranges, s.lead)
    };
    driver.click_table_row(id, 3, Modifiers::NONE).unwrap();
    driver.click_table_row(id, 6, Modifiers::SHIFT).unwrap();
    assert_eq!(sel(&driver), (vec![RowRange::new(3, 4).unwrap()], Some(6)));
    driver.click_table_row(id, 9, Modifiers::CONTROL).unwrap();
    driver.click_table_row(id, 11, Modifiers::SHIFT).unwrap();
    // From the anchor the Ctrl-click moved to (9), not the first (3).
    assert_eq!(sel(&driver), (vec![RowRange::new(9, 3).unwrap()], Some(11)));
    driver.key_press(W, Key::Space, Modifiers::CONTROL).unwrap();
    driver.pump(SETTLE);
    assert_eq!(
        sel(&driver),
        (vec![RowRange::new(9, 2).unwrap()], Some(11)),
        "Ctrl-Space takes the lead row out"
    );
    driver.key_press(W, Key::Space, Modifiers::CONTROL).unwrap();
    driver.pump(SETTLE);
    assert_eq!(sel(&driver), (vec![RowRange::new(9, 3).unwrap()], Some(11)));
    assert!(driver.take_error().is_none());
}

/// A press on a disabled row focuses the table, reports the click's
/// selection, and the core answers with the selection it keeps (the W6-C
/// ruling, as the headless reference does).
#[test]
fn a_press_on_a_disabled_row_focuses_the_table_and_the_core_keeps_the_selection() {
    let _serial = serial();
    let mut driver = start(machines(10, false));
    let id = table_of(&driver);
    driver.click_table_row(id, 1, Modifiers::NONE).unwrap();
    driver.pump(SETTLE);
    driver.take_events();
    driver.click_table_row(id, 2, Modifiers::NONE).unwrap();
    driver.pump(SETTLE);
    let events = driver.take_events();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::RowSelectionChanged { id: t, .. } if *t == id)),
        "no RowSelectionChanged: {events:?}"
    );
    assert_eq!(driver.focused(), Some(id));
    let s = driver.table_selection(id).unwrap();
    assert_eq!(
        (s.ranges, s.lead),
        (vec![RowRange::new(1, 1).unwrap()], Some(1))
    );
    assert!(driver.take_error().is_none());
}

/// Rows with a hosted field each.
fn notes(count: u32) -> App {
    App::new().window(
        Window::new("Notes", move || {
            Table::new(move || (0..count).collect(), |i: &u32| *i)
                .label("Notes")
                .column(TableColumn::new("name", "Name", |i: &u32| {
                    Cell::text(format!("Machine {i}"))
                }))
                .column(TableColumn::new("note", "Note", |i: &u32| {
                    let i = *i;
                    Cell::view(move || TextInput::new().placeholder(format!("Note {i}")))
                }))
                .into()
        })
        .size(420.0, 400.0),
    )
}

/// The `n`th hosted widget of `kind`, by creation.
fn hosted(driver: &Win32TestDriver, kind: WidgetKind, n: usize) -> WidgetId {
    let st = driver.session().shared.state.borrow();
    let mut ids: Vec<u64> = st
        .widgets
        .iter()
        .filter(|(_, w)| w.kind == kind)
        .map(|(id, _)| *id)
        .collect();
    ids.sort();
    WidgetId(ids[n])
}

fn composing(driver: &Win32TestDriver, id: WidgetId) -> bool {
    let st = driver.session().shared.state.borrow();
    st.widgets.get(&id.0).is_some_and(|w| w.composing)
}

/// A hosted field keeps its text, its focus and its composition while its
/// row is out of view and other rows have taken the place it had; its
/// window stays mapped, outside the rows' clip.
#[test]
fn a_hosted_field_keeps_text_focus_and_composition_out_of_view() {
    let _serial = serial();
    let mut driver = start(notes(200));
    let id = table_of(&driver);
    let field = hosted(&driver, WidgetKind::TextInput, 2);
    driver.perform(field, NativeAction::Focus);
    driver.perform(field, NativeAction::SetText("kept".into()));
    driver.pump(SETTLE);
    driver.compose_text(field, "かな").unwrap();
    assert!(composing(&driver, field));
    driver.scroll_table(id, 150).unwrap();
    driver.pump(SETTLE);
    // Its place is another row's now; the field is still there, composing.
    assert!(driver.widgets().contains(&field), "the field went");
    assert!(composing(&driver, field), "the composition ended");
    assert_eq!(driver.focused(), Some(field));
    let visible = driver.snapshot(field).map(|s| !s.hidden);
    assert_eq!(visible, Some(true), "a pinned host is never hidden");
    driver.commit_composition(field, "かな").unwrap();
    driver.scroll_table(id, 0).unwrap();
    driver.pump(SETTLE);
    let text = driver.snapshot(field).and_then(|s| s.text);
    assert_eq!(text.as_deref(), Some("keptかな"));
    assert_eq!(driver.focused(), Some(field));
    assert!(driver.take_error().is_none());
}

/// A hosted slider held mid-drag holds its row (`RowHeld`) while it is
/// scrolled out of view, and lets go when the drag ends.
#[test]
fn a_hosted_slider_mid_drag_holds_its_row() {
    use windows::Win32::Foundation::{POINT, RECT};
    use windows::Win32::Graphics::Gdi::MapWindowPoints;
    use windows::Win32::UI::Controls::TBM_GETTHUMBRECT;
    use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
    let _serial = serial();
    let mut driver = start(
        App::new().window(
            Window::new("Levels", || {
                Table::new(|| (0..200u32).collect(), |i: &u32| *i)
                    .label("Levels")
                    .column(TableColumn::new("name", "Name", |i: &u32| {
                        Cell::text(format!("Machine {i}"))
                    }))
                    .column(TableColumn::new("level", "Level", |_: &u32| {
                        Cell::view(|| Slider::new(0.0, 100.0))
                    }))
                    .into()
            })
            .size(420.0, 400.0),
        ),
    );
    let id = table_of(&driver);
    let slider = hosted(&driver, WidgetKind::Slider, 1);
    let hwnd = driver.session().shared.state.borrow().widgets[&slider.0].hwnd;
    let root = driver.window_hwnd(W).unwrap();
    let scale = driver.window_scale(W);
    let mut thumb = RECT::default();
    // SAFETY: a live trackbar; the rect is valid for the reply.
    let (x, y) = unsafe {
        SendMessageW(
            hwnd,
            TBM_GETTHUMBRECT,
            None,
            Some(windows::Win32::Foundation::LPARAM(
                &mut thumb as *mut RECT as isize,
            )),
        );
        let mut p = [POINT {
            x: (thumb.left + thumb.right) / 2,
            y: (thumb.top + thumb.bottom) / 2,
        }];
        MapWindowPoints(Some(hwnd), Some(root), &mut p);
        (p[0].x as f32 / scale, p[0].y as f32 / scale)
    };
    driver.take_events();
    driver
        .pointer_down(W, (x, y), PointerButton::Primary, Modifiers::NONE)
        .unwrap();
    driver
        .pointer_move(W, (x + 20.0, y), Modifiers::NONE)
        .unwrap();
    driver.pump(SETTLE);
    let held = |events: &[Event], on: bool| {
        events
            .iter()
            .any(|e| matches!(e, Event::RowHeld { id: t, held, .. } if *t == id && *held == on))
    };
    let events = driver.take_events();
    assert!(held(&events, true), "no RowHeld: {events:?}");
    driver.scroll_table(id, 150).unwrap();
    driver.pump(SETTLE);
    assert!(driver.widgets().contains(&slider), "the held slider went");
    driver
        .pointer_up(W, (x + 20.0, y), PointerButton::Primary, Modifiers::NONE)
        .unwrap();
    driver.pump(SETTLE);
    let events = driver.take_events();
    assert!(held(&events, false), "the row was not let go: {events:?}");
    assert!(driver.take_error().is_none());
}

/// §3.6, Win32 Table: Grid.RowCount, Grid.GetItem(5000, 0), its Name.
#[test]
fn ui_automation_reaches_row_5000_of_a_table_through_the_grid() {
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationGridPattern, UIA_DataGridControlTypeId,
        UIA_GridPatternId,
    };
    let _serial = serial();
    let mut driver = start(machines(10_000, false));
    driver.a11y_tree().expect("UI Automation dump");
    let id = table_of(&driver);
    let hwnd = driver.session().shared.state.borrow().widgets[&id.0].hwnd;
    // SAFETY: COM on this thread (the driver initialized it); calls on
    // live objects.
    let (kind, count, name) = unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
        let root = automation.ElementFromHandle(hwnd).unwrap();
        let grid: IUIAutomationGridPattern = root.GetCurrentPatternAs(UIA_GridPatternId).unwrap();
        let count = grid.CurrentRowCount().unwrap();
        let cell = grid.GetItem(5000, 0).unwrap();
        (
            root.CurrentControlType().unwrap(),
            count,
            cell.CurrentName().unwrap().to_string(),
        )
    };
    assert_eq!(kind, UIA_DataGridControlTypeId);
    assert_eq!(count, 10_000);
    assert_eq!(name, "Machine 5000");
    assert!(driver.take_error().is_none());
}

/// §3.6, Win32 List: FindItemByProperty(null, Name, "Row 5000"),
/// VirtualizedItem.Realize, then Name, PositionInSet and SizeOfSet.
#[test]
fn ui_automation_finds_and_realizes_row_5000_of_a_list() {
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationItemContainerPattern,
        IUIAutomationVirtualizedItemPattern, UIA_ItemContainerPatternId, UIA_ListControlTypeId,
        UIA_NamePropertyId, UIA_PositionInSetPropertyId, UIA_SizeOfSetPropertyId,
        UIA_VirtualizedItemPatternId,
    };
    let _serial = serial();
    let mut driver = start(
        App::new().window(
            Window::new("Rows", || {
                List::new(
                    || (0..10_000u32).collect(),
                    |i: &u32| *i,
                    |i: &u32| ListRow::new(format!("Row {i}")),
                )
                .label("Rows")
                .build_rows(BuildRows::Visible)
                .into()
            })
            .size(360.0, 400.0),
        ),
    );
    driver.a11y_tree().expect("UI Automation dump");
    let id = table_of(&driver);
    let hwnd = driver.session().shared.state.borrow().widgets[&id.0].hwnd;
    // SAFETY: COM on this thread (the driver initialized it); calls on
    // live objects.
    let (kind, name, place, size) = unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
        let root = automation.ElementFromHandle(hwnd).unwrap();
        let items: IUIAutomationItemContainerPattern = root
            .GetCurrentPatternAs(UIA_ItemContainerPatternId)
            .unwrap();
        let row = items
            .FindItemByProperty(None, UIA_NamePropertyId, &VARIANT::from("Row 5000"))
            .unwrap();
        let virtualized: IUIAutomationVirtualizedItemPattern = row
            .GetCurrentPatternAs(UIA_VirtualizedItemPatternId)
            .unwrap();
        virtualized.Realize().unwrap();
        let place = row
            .GetCurrentPropertyValue(UIA_PositionInSetPropertyId)
            .unwrap();
        let size = row
            .GetCurrentPropertyValue(UIA_SizeOfSetPropertyId)
            .unwrap();
        (
            root.CurrentControlType().unwrap(),
            row.CurrentName().unwrap().to_string(),
            i32::try_from(&place).unwrap(),
            i32::try_from(&size).unwrap(),
        )
    };
    assert_eq!(kind, UIA_ListControlTypeId);
    assert_eq!(name, "Row 5000");
    assert_eq!((place, size), (5001, 10_000));
    driver.pump(SETTLE);
    assert!(
        driver.table_rows_in_view(id).unwrap().contains(&5000),
        "not realized in view"
    );
    assert!(driver.take_error().is_none());
}

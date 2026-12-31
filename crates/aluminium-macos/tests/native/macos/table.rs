//! The AppKit table (W6-G, WAVE6.md §3.4–§3.6, §9.8): `NSTableView` driven
//! through `-[NSApplication sendEvent:]` (clicks, keys, wheel events), read
//! back from what the table holds and what its views show, and asked by an
//! accessibility client through AppKit's accessibility API.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use aluminium_core::components::content::{
    Activation, BuildRows, Cell, List, ListRow, ListStyle, RowStore, SortOrder, Table, TableColumn,
    TableColumnWidth, TableLayout,
};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    AnchorRule, Key, Modifiers, Mutation, PointerButton, RowEdit, RowRange, WidgetId, WidgetKind,
    WindowId,
};
use aluminium_core::theme::{Length, TextRole, ThemePlace};
use aluminium_core::WindowAppearance;
use aluminium_macos::MacosTestDriver;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{msg_send, MainThreadOnly, Message};
use objc2_app_kit::{
    NSEvent, NSEventModifierFlags, NSEventType, NSScrollView, NSScrollerStyle, NSTableView, NSView,
};
use objc2_foundation::{NSArray, NSNumber, NSPoint, NSString};

use super::common::{driver, find_text, make_key, SETTLE};

pub const TESTS: &[(&str, fn())] = &[
    (
        "table::a_table_mounts_and_scrolls_at_every_size",
        a_table_mounts_and_scrolls_at_every_size,
    ),
    (
        "table::a_fling_through_100_000_rows_draws_no_placeholder_and_no_wrong_row",
        a_fling_through_100_000_rows_draws_no_placeholder_and_no_wrong_row,
    ),
    (
        "table::shift_click_extends_from_the_anchor_and_command_click_toggles",
        shift_click_extends_from_the_anchor_and_command_click_toggles,
    ),
    (
        "table::a_double_click_is_two_clicks_of_one_row",
        a_double_click_is_two_clicks_of_one_row,
    ),
    (
        "table::a_reset_brings_the_native_rows_back_after_a_refused_edit",
        a_reset_brings_the_native_rows_back_after_a_refused_edit,
    ),
    (
        "table::a_drag_over_rows_activates_none",
        a_drag_over_rows_activates_none,
    ),
    (
        "table::a_click_activates_by_the_modifiers_of_its_press",
        a_click_activates_by_the_modifiers_of_its_press,
    ),
    (
        "table::a_press_on_blank_space_is_no_first_click",
        a_press_on_blank_space_is_no_first_click,
    ),
    (
        "table::a_double_click_in_a_composed_list_is_two_clicks_of_one_row",
        a_double_click_in_a_composed_list_is_two_clicks_of_one_row,
    ),
    (
        "table::a_click_whose_row_its_handler_removed_activates_nothing",
        a_click_whose_row_its_handler_removed_activates_nothing,
    ),
    (
        "table::space_continues_a_typed_prefix_and_toggles_nothing",
        space_continues_a_typed_prefix_and_toggles_nothing,
    ),
    (
        "table::a_press_on_a_disabled_row_focuses_the_table_and_the_core_keeps_the_selection",
        a_press_on_a_disabled_row_focuses_the_table_and_the_core_keeps_the_selection,
    ),
    (
        "table::a_hosted_field_keeps_text_focus_and_marked_text_out_of_view",
        a_hosted_field_keeps_text_focus_and_marked_text_out_of_view,
    ),
    (
        "table::a_hosted_field_stays_when_its_rows_text_changes",
        a_hosted_field_stays_when_its_rows_text_changes,
    ),
    (
        "table::a_hosted_slider_mid_drag_holds_its_row",
        a_hosted_slider_mid_drag_holds_its_row,
    ),
    (
        "table::a_hosted_slider_that_goes_mid_drag_lets_go_of_its_row",
        a_hosted_slider_that_goes_mid_drag_lets_go_of_its_row,
    ),
    (
        "table::accessibility_reaches_row_5000_of_a_table",
        accessibility_reaches_row_5000_of_a_table,
    ),
    (
        "table::accessibility_reaches_row_5000_of_a_list",
        accessibility_reaches_row_5000_of_a_list,
    ),
    (
        "table::a_lists_one_column_spans_the_list",
        a_lists_one_column_spans_the_list,
    ),
    (
        "table::cell_text_lines_up_under_the_header_titles",
        cell_text_lines_up_under_the_header_titles,
    ),
    (
        "table::rows_scrolled_under_the_header_do_not_show_through",
        rows_scrolled_under_the_header_do_not_show_through,
    ),
    (
        "table::legacy_scroll_bars_take_no_column",
        legacy_scroll_bars_take_no_column,
    ),
    (
        "table::the_header_is_as_tall_as_the_theme_says",
        the_header_is_as_tall_as_the_theme_says,
    ),
    (
        "table::the_first_row_starts_under_the_header_as_in_a_plain_table",
        the_first_row_starts_under_the_header_as_in_a_plain_table,
    ),
    (
        "table::flexible_columns_end_at_the_tables_edge",
        flexible_columns_end_at_the_tables_edge,
    ),
    (
        "table::a_long_title_is_no_bound_for_its_column",
        a_long_title_is_no_bound_for_its_column,
    ),
    (
        "table::a_resize_forgets_heights_and_keeps_the_topmost_row",
        a_resize_forgets_heights_and_keeps_the_topmost_row,
    ),
    (
        "table::a_hosted_detail_reads_on_the_selection_drawn",
        a_hosted_detail_reads_on_the_selection_drawn,
    ),
    (
        "table::a_context_click_asks_for_the_rows_menu",
        a_context_click_asks_for_the_rows_menu,
    ),
    (
        "table::a_disabled_table_takes_no_click_and_no_key",
        a_disabled_table_takes_no_click_and_no_key,
    ),
];

const W: WindowId = WindowId(1);

/// `count` rows titled "Machine <i>", with a CPU column; row 2 disabled.
fn machines(count: u32, multiple: bool) -> App {
    machines_in(count, multiple, WindowAppearance::System)
}

/// [`machines`], in a window of this appearance.
fn machines_in(count: u32, multiple: bool, appearance: WindowAppearance) -> App {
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
            table = if multiple {
                table.multi_selection(signal(Vec::<u32>::new()))
            } else {
                table.selection(signal(None::<u32>))
            };
            table.into()
        })
        .appearance(appearance)
        .size(420.0, 400.0),
    )
}

/// 200 rows in columns that leave room free after the last one.
fn fixed_machines(appearance: WindowAppearance) -> App {
    let fixed = |points| TableColumnWidth::Fixed(Length::Points(points));
    App::new().window(
        Window::new("Machines", move || {
            Table::new(|| (0..200u32).collect(), |i: &u32| *i)
                .label("Machines")
                .column(
                    TableColumn::new("name", "Name", |i: &u32| Cell::text(format!("Machine {i}")))
                        .width(fixed(110.0)),
                )
                .column(
                    TableColumn::new("cpu", "CPU", |i: &u32| {
                        Cell::number(format!("{}%", i % 100))
                    })
                    .width(fixed(90.0)),
                )
                .into()
        })
        .appearance(appearance)
        .size(420.0, 400.0),
    )
}

/// The `n`th native widget of `kind`, by id.
fn nth(driver: &MacosTestDriver, kind: WidgetKind, n: usize) -> WidgetId {
    let mut ids: Vec<WidgetId> = driver
        .widget_ids()
        .into_iter()
        .filter(|&id| driver.snapshot(id).is_some_and(|s| s.kind == kind))
        .collect();
    ids.sort();
    ids[n]
}

fn table_of(driver: &MacosTestDriver) -> WidgetId {
    nth(driver, WidgetKind::Table, 0)
}

/// The `NSTableView` of table `id`.
fn table_view(driver: &MacosTestDriver, id: WidgetId) -> Retained<NSTableView> {
    let scroll = driver
        .view(id)
        .expect("a view")
        .downcast::<NSScrollView>()
        .expect("a scroll view");
    scroll
        .documentView()
        .expect("a document view")
        .downcast::<NSTableView>()
        .expect("an NSTableView")
}

/// Every frame drawn since the last call holds the rows it shows, each the
/// right one: no placeholder (§2.1: the rows in view arrive in the reply to
/// `RowsVisible`, before AppKit draws) and no wrong row. Read back from the
/// cell views AppKit lays out, not from the model.
fn assert_frames_whole(driver: &mut MacosTestDriver, id: WidgetId) -> usize {
    let frames = driver.presented(id).expect("presented");
    for frame in &frames {
        assert!(!frame.rows.is_empty(), "a frame with no rows");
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

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// This thread's CPU time: what the frame-time numbers quote, since the
/// machine's load stretches wall time (W6-E, W6-P).
pub fn thread_cpu() -> Duration {
    extern "C" {
        fn clock_gettime_nsec_np(clock: u32) -> u64;
    }
    const CLOCK_THREAD_CPUTIME_ID: u32 = 16;
    // SAFETY: a libSystem function with no preconditions.
    Duration::from_nanos(unsafe { clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID) })
}

/// The render times of `frames`, sorted.
fn renders(frames: Vec<aluminium_core::inspect::FrameTime>) -> Vec<Duration> {
    let mut times: Vec<Duration> = frames.iter().map(|f| f.render).collect();
    times.sort();
    times
}

/// Mount and scroll at 1,000, 100,000 and 1,000,000 rows: each mounts with
/// only the rows in view built, scrolls to its middle and a notch at a
/// time, and draws no placeholder on the way. The times are printed for
/// the PR (reported, never gated on): wall time and this thread's CPU time.
fn a_table_mounts_and_scrolls_at_every_size() {
    for count in [1_000u32, 100_000, 1_000_000] {
        let (wall, cpu) = (Instant::now(), thread_cpu());
        let mut driver = MacosTestDriver::new(machines(count, false)).expect("driver");
        let id = table_of(&driver);
        assert!(driver.pump_until(Duration::from_secs(60), |d| {
            d.table_rows_in_view(id)
                .is_ok_and(|r| r.first() == Some(&0))
                && d.table_rows(id).is_ok_and(|r| !r.is_empty())
        }));
        let (mount_wall, mount_cpu) = (wall.elapsed(), thread_cpu() - cpu);
        driver.pump(SETTLE);
        driver.frame_times().unwrap();
        assert!(
            assert_frames_whole(&mut driver, id) > 0,
            "no frame at mount"
        );
        let held = driver.table_rows(id).unwrap().len();
        assert!(held < 200, "{held} rows held of {count}");
        make_key(&mut driver, W);
        let (wall, cpu) = (Instant::now(), thread_cpu());
        driver.scroll_table(id, count / 2).expect("scroll");
        let (jump_wall, jump_cpu) = (wall.elapsed(), thread_cpu() - cpu);
        assert_eq!(
            driver.table_rows_in_view(id).unwrap().first(),
            Some(&(count / 2))
        );
        driver.pump(SETTLE);
        assert_frames_whole(&mut driver, id);
        let jump = renders(driver.frame_times().unwrap());
        // Then a notch at a time (three rows), as a wheel scrolls.
        let mut top = count / 2;
        let cpu = thread_cpu();
        for _ in 0..30 {
            top += 3;
            driver.scroll_table(id, top).expect("scroll a notch");
        }
        let notches_cpu = thread_cpu() - cpu;
        assert_frames_whole(&mut driver, id);
        let notches = renders(driver.frame_times().unwrap());
        // The app's jump (`RowsHandle::scroll_to`, the gallery's "Go to
        // Row"): the core's `ScrollToRow`, to a quarter of the way.
        let quarter = count / 4;
        let (wall, cpu) = (Instant::now(), thread_cpu());
        driver.apply(vec![aluminium_core::protocol::Mutation::ScrollToRow {
            id,
            index: quarter,
            align: aluminium_core::protocol::RowAlign::Start,
        }]);
        assert!(driver.pump_until(Duration::from_secs(10), |d| {
            d.table_rows_in_view(id)
                .is_ok_and(|r| r.first() == Some(&quarter))
                && d.table_rows(id)
                    .is_ok_and(|r| r.iter().any(|row| row.index == quarter))
        }));
        let (to_row_wall, to_row_cpu) = (wall.elapsed(), thread_cpu() - cpu);
        driver.pump(SETTLE);
        assert_frames_whole(&mut driver, id);
        println!(
            "table timing: {count} rows: mount {:.1} ms wall, {:.1} ms CPU; \
             jump to row {} {:.1} ms wall, {:.1} ms CPU ({} frames, render max {:.2} ms); \
             30 notches: {:.1} ms CPU, {} frames, render median {:.2} ms, max {:.2} ms; \
             scroll_to row {quarter}: {:.1} ms wall, {:.1} ms CPU",
            ms(mount_wall),
            ms(mount_cpu),
            count / 2,
            ms(jump_wall),
            ms(jump_cpu),
            jump.len(),
            ms(jump.last().copied().unwrap_or_default()),
            ms(notches_cpu),
            notches.len(),
            ms(notches.get(notches.len() / 2).copied().unwrap_or_default()),
            ms(notches.last().copied().unwrap_or_default()),
            ms(to_row_wall),
            ms(to_row_cpu),
        );
        assert!(
            notches.len() >= 15,
            "only {} frames for 30 notches",
            notches.len()
        );
        assert_eq!(driver.table_misses(id).unwrap(), 0, "a placeholder in view");
    }
}

/// A fling through 100,000 rows, wheel events of 1,250 rows at a time:
/// every frame drawn on the way holds its rows, each the right one.
fn a_fling_through_100_000_rows_draws_no_placeholder_and_no_wrong_row() {
    let mut d = driver(machines(100_000, false));
    let id = table_of(&d);
    make_key(&mut d, W);
    d.presented(id).unwrap();
    let mut frames = 0;
    let mut top = 0;
    while top < 99_000 {
        top += 1_250;
        d.scroll_table(id, top).expect("scroll");
        frames += assert_frames_whole(&mut d, id);
    }
    assert!(frames > 10, "only {frames} frames drawn");
    assert_eq!(d.table_misses(id).unwrap(), 0, "a placeholder in view");
}

fn has(d: &MacosTestDriver, id: WidgetId, row: u32) -> bool {
    d.table_selection(id)
        .unwrap()
        .ranges
        .iter()
        .any(|r| (r.first..r.first + r.count).contains(&row))
}

/// Shift-click extends from the anchor; Command-click adds a row apart and
/// moves the anchor, and takes a selected row out.
fn shift_click_extends_from_the_anchor_and_command_click_toggles() {
    let mut d = driver(machines(50, true));
    let id = table_of(&d);
    let sel = |d: &MacosTestDriver| {
        let s = d.table_selection(id).unwrap();
        (s.ranges, s.lead)
    };
    // Row 2 is disabled: the rows here keep clear of it.
    d.click_table_row(id, 3, Modifiers::NONE).unwrap();
    d.click_table_row(id, 5, Modifiers::SHIFT).unwrap();
    assert_eq!(sel(&d), (vec![RowRange::new(3, 3).unwrap()], Some(5)));
    d.click_table_row(id, 7, Modifiers::META).unwrap();
    assert!(has(&d, id, 7) && has(&d, id, 3), "Command-click adds a row");
    d.click_table_row(id, 9, Modifiers::SHIFT).unwrap();
    // From the anchor the Command-click moved to (7), not the first (3).
    assert!(has(&d, id, 7) && has(&d, id, 8) && has(&d, id, 9) && !has(&d, id, 6));
    assert_eq!(d.table_selection(id).unwrap().lead, Some(9));
    d.click_table_row(id, 8, Modifiers::META).unwrap();
    assert!(!has(&d, id, 8), "Command-click takes a selected row out");
    assert!(has(&d, id, 7) && has(&d, id, 9));
}

/// Ten rows; selecting row 5 takes it out, so row 6 comes into its place.
/// The rows activated go to `activated`.
fn shrinking(activation: Activation, activated: Rc<RefCell<Vec<u32>>>) -> App {
    App::new().window(
        Window::new("Machines", move || {
            let rows = signal((0..10u32).collect::<Vec<_>>());
            let selected = signal(None::<u32>);
            effect(move || {
                if selected.get() == Some(5) {
                    rows.update(|rows| rows.retain(|r| *r != 5));
                }
            });
            let activated = activated.clone();
            Table::new(move || rows.get(), |i: &u32| *i)
                .label("Machines")
                .column(TableColumn::new("name", "Name", |i: &u32| {
                    Cell::text(format!("Machine {i}"))
                }))
                .selection(selected)
                .activation(activation)
                .on_activate(move |rows: Vec<u32>| activated.borrow_mut().extend(rows))
                .into()
        })
        .size(420.0, 400.0),
    )
}

/// The `count`th click of a series at the middle of row `index`.
fn click_nth(d: &mut MacosTestDriver, id: WidgetId, index: u32, count: u32) {
    let table = table_view(d, id);
    make_key(d, W);
    let rect = table.rectOfRow(index as isize);
    let at = table.convertPoint_toView(
        NSPoint::new(rect.origin.x + 12.0, rect.origin.y + rect.size.height / 2.0),
        None,
    );
    let height = d
        .window(W)
        .unwrap()
        .contentView()
        .unwrap()
        .frame()
        .size
        .height;
    let (x, y) = (at.x as f32, (height - at.y) as f32);
    d.pointer_down_with(W, x, y, PointerButton::Primary, Modifiers::NONE, count)
        .unwrap();
    d.pointer_up(W, x, y, PointerButton::Primary).unwrap();
    d.pump(SETTLE);
}

/// The first click's handler brings another row under the pointer: the
/// second click selects that one, and does not activate it.
fn a_double_click_is_two_clicks_of_one_row() {
    let activated = Rc::new(RefCell::new(Vec::new()));
    let mut d = driver(shrinking(Activation::DoubleClick, activated.clone()));
    let id = table_of(&d);
    click_nth(&mut d, id, 3, 1);
    click_nth(&mut d, id, 3, 2);
    assert_eq!(*activated.borrow(), [3], "a double click of one row");
    click_nth(&mut d, id, 5, 1);
    assert_eq!(d.table_rows(id).unwrap()[5].title, "Machine 6");
    click_nth(&mut d, id, 5, 2);
    assert_eq!(*activated.borrow(), [3], "it activated the row that came");
    assert_eq!(d.table_selection(id).unwrap().lead, Some(5));
}

/// A press on the blank space below the rows, and a row comes under the
/// pointer before the next one: AppKit counts two, the row was clicked once.
fn a_press_on_blank_space_is_no_first_click() {
    let activated = Rc::new(RefCell::new(Vec::new()));
    let heard = activated.clone();
    let list = Rc::new(RefCell::new(None::<Signal<Vec<u32>>>));
    let given = list.clone();
    let mut d = driver(
        App::new().window(
            Window::new("Machines", move || {
                let rows = signal((0..4u32).collect::<Vec<_>>());
                *given.borrow_mut() = Some(rows);
                let heard = heard.clone();
                Table::new(move || rows.get(), |i: &u32| *i)
                    .label("Machines")
                    .column(TableColumn::new("name", "Name", |i: &u32| {
                        Cell::text(format!("Machine {i}"))
                    }))
                    .selection(signal(None::<u32>))
                    .activation(Activation::DoubleClick)
                    .on_activate(move |rows: Vec<u32>| heard.borrow_mut().extend(rows))
                    .into()
            })
            .size(420.0, 400.0),
        ),
    );
    let id = table_of(&d);
    make_key(&mut d, W);
    let table = table_view(&d, id);
    let rect = table.rectOfRow(3);
    let at = table.convertPoint_toView(
        NSPoint::new(rect.origin.x + 12.0, rect.origin.y + rect.size.height / 2.0),
        None,
    );
    let content = d.window(W).unwrap().contentView().unwrap();
    let (x, y) = (at.x as f32, (content.frame().size.height - at.y) as f32);
    let rows = list.borrow().expect("built");
    let set = |d: &mut MacosTestDriver, count: u32| {
        rows.set((0..count).collect());
        let batch = d.core().flush();
        d.apply(batch);
        d.run_for(SETTLE);
        assert_eq!(table.numberOfRows(), count as isize);
    };
    let press = |d: &mut MacosTestDriver, count: u32| {
        d.pointer_down_with(W, x, y, PointerButton::Primary, Modifiers::NONE, count)
            .unwrap();
        d.pointer_up(W, x, y, PointerButton::Primary).unwrap();
        d.pump(SETTLE);
    };
    set(&mut d, 3);
    press(&mut d, 1);
    set(&mut d, 4);
    press(&mut d, 2);
    assert_eq!(d.table_selection(id).unwrap().lead, Some(3), "it selects");
    assert_eq!(*activated.borrow(), [0u32; 0], "it was clicked once");
    press(&mut d, 1);
    press(&mut d, 2);
    assert_eq!(*activated.borrow(), [3]);
}

/// The same in a list whose rows are views: there too AppKit counts the
/// clicks by place alone.
fn a_double_click_in_a_composed_list_is_two_clicks_of_one_row() {
    let activated = Rc::new(RefCell::new(Vec::new()));
    let heard = activated.clone();
    let mut d = driver(
        App::new().window(
            Window::new("Machines", move || {
                let rows = signal((0..6u32).collect::<Vec<_>>());
                let selected = signal(None::<u32>);
                effect(move || {
                    if selected.get() == Some(3) {
                        rows.update(|rows| rows.retain(|r| *r != 3));
                    }
                });
                let heard = heard.clone();
                List::new(
                    move || rows.get(),
                    |i: &u32| *i,
                    |i: &u32| ListRow::new(format!("Machine {i}")),
                )
                .label("Machines")
                .selection(selected)
                .on_activate(move |rows: Vec<u32>| heard.borrow_mut().extend(rows))
                .into()
            })
            .size(420.0, 400.0),
        ),
    );
    make_key(&mut d, W);
    let mut click = |row: &str, count: u32| {
        let text = find_text(&d, row);
        let view = d.view(text).expect("a view");
        let rect = view.convertRect_toView(view.bounds(), None);
        let content = d.window(W).unwrap().contentView().unwrap();
        let x = (rect.origin.x + 4.0) as f32;
        let y = (content.frame().size.height - rect.origin.y - rect.size.height / 2.0) as f32;
        d.pointer_down_with(W, x, y, PointerButton::Primary, Modifiers::NONE, count)
            .unwrap();
        d.pointer_up(W, x, y, PointerButton::Primary).unwrap();
        d.pump(SETTLE);
        (x, y)
    };
    click("Machine 1", 1);
    click("Machine 1", 2);
    assert_eq!(*activated.borrow(), [1], "a double click of one row");
    let place = click("Machine 3", 1);
    assert_eq!(click("Machine 4", 2), place, "it came under the pointer");
    assert_eq!(*activated.borrow(), [1], "it activated the row that came");
}

/// With one click to activate: the row that took the place of the one
/// clicked is not activated for it.
fn a_click_whose_row_its_handler_removed_activates_nothing() {
    let activated = Rc::new(RefCell::new(Vec::new()));
    let mut d = driver(shrinking(Activation::SingleClick, activated.clone()));
    let id = table_of(&d);
    click_nth(&mut d, id, 3, 1);
    assert_eq!(*activated.borrow(), [3], "a click activates its row");
    click_nth(&mut d, id, 5, 1);
    assert_eq!(d.table_rows(id).unwrap()[5].title, "Machine 6");
    assert_eq!(*activated.borrow(), [3], "it activated the row that came");
}

/// A core bug: an edit that skips a revision. AppKit's rows stay as they
/// are, and follow the next `Reset`.
fn a_reset_brings_the_native_rows_back_after_a_refused_edit() {
    let mut d = driver(machines(10, false));
    let id = table_of(&d);
    let table = table_view(&d, id);
    let mut reset = |revision, count| {
        d.apply(vec![Mutation::EditRows {
            id,
            revision,
            edit: RowEdit::Reset {
                count,
                held: Vec::new(),
            },
            anchor: AnchorRule::KeepTop,
        }]);
        table.numberOfRows()
    };
    assert_eq!(reset(50, 20), 10, "it skips");
    assert_eq!(reset(51, 30), 30, "it did not come back");
}

/// A press on row 3 dragged to row 7: AppKit selects the row it was dragged
/// to, and the row pressed is not activated for it.
fn a_drag_over_rows_activates_none() {
    let activated = Rc::new(RefCell::new(Vec::new()));
    let mut d = driver(shrinking(Activation::SingleClick, activated.clone()));
    let id = table_of(&d);
    click_nth(&mut d, id, 2, 1);
    assert_eq!(*activated.borrow(), [2], "a click activates its row");
    let table = table_view(&d, id);
    let window = d.window(W).unwrap();
    let event = |kind, row| {
        let rect = table.rectOfRow(row);
        let at = NSPoint::new(rect.origin.x + 12.0, rect.origin.y + rect.size.height / 2.0);
        NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind,
            table.convertPoint_toView(at, None),
            NSEventModifierFlags::empty(),
            0.0,
            window.windowNumber(),
            None,
            0,
            1,
            1.0,
        )
        .expect("an event")
    };
    let app = objc2_app_kit::NSApplication::sharedApplication(table.mtm());
    // AppKit tracks the press in a loop of its own: what follows it waits.
    app.postEvent_atStart(&event(NSEventType::LeftMouseDragged, 7), false);
    app.postEvent_atStart(&event(NSEventType::LeftMouseUp, 7), false);
    app.sendEvent(&event(NSEventType::LeftMouseDown, 3));
    d.pump(SETTLE);
    assert_eq!(d.table_selection(id).unwrap().lead, Some(7), "no drag");
    assert_eq!(*activated.borrow(), [2], "the drag activated a row");
}

/// Shift let go before the button is still a Shift-click, which activates
/// nothing; pressed only after the button, the click is a plain one.
fn a_click_activates_by_the_modifiers_of_its_press() {
    let shift = NSEventModifierFlags::Shift;
    let none = NSEventModifierFlags::empty();
    for (press, release, expected) in [(shift, none, &[][..]), (none, shift, &[3][..])] {
        let activated = Rc::new(RefCell::new(Vec::new()));
        let mut d = driver(shrinking(Activation::SingleClick, activated.clone()));
        let id = table_of(&d);
        let table = table_view(&d, id);
        let window = d.window(W).unwrap();
        let rect = table.rectOfRow(3);
        let at = NSPoint::new(rect.origin.x + 12.0, rect.origin.y + rect.size.height / 2.0);
        let event = |kind, flags| {
            NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                kind,
                table.convertPoint_toView(at, None),
                flags,
                0.0,
                window.windowNumber(),
                None,
                0,
                1,
                1.0,
            )
            .expect("an event")
        };
        let app = objc2_app_kit::NSApplication::sharedApplication(table.mtm());
        app.postEvent_atStart(&event(NSEventType::LeftMouseUp, release), false);
        app.sendEvent(&event(NSEventType::LeftMouseDown, press));
        d.pump(SETTLE);
        assert_eq!(d.table_selection(id).unwrap().lead, Some(3), "no click");
        assert_eq!(*activated.borrow(), expected, "pressed with {press:?}");
    }
}

/// On macOS Space toggles nothing (§3.5: Ctrl-Space toggles on Windows and
/// GNOME only): it continues a typed prefix, and alone it passes.
fn space_continues_a_typed_prefix_and_toggles_nothing() {
    let mut d = driver(machines(50, true));
    let id = table_of(&d);
    d.click_table_row(id, 4, Modifiers::NONE).unwrap();
    let before = d.table_selection(id).unwrap();
    // Alone, Space and Ctrl-Space leave the selection.
    d.key_press(W, Key::Space, Modifiers::NONE).unwrap();
    d.key_press(W, Key::Space, Modifiers::CONTROL).unwrap();
    d.pump(SETTLE);
    let after = d.table_selection(id).unwrap();
    assert_eq!((after.ranges, after.lead), (before.ranges, before.lead));
    // Typed, it is part of the prefix: "machine 1" finds row 1, the first
    // title it starts.
    for c in "machine".chars() {
        d.key_press(W, Key::Character(c), Modifiers::NONE).unwrap();
    }
    d.key_press(W, Key::Space, Modifiers::NONE).unwrap();
    d.key_press(W, Key::Character('1'), Modifiers::NONE)
        .unwrap();
    d.key_press(W, Key::Character('2'), Modifiers::NONE)
        .unwrap();
    d.pump(SETTLE);
    let s = d.table_selection(id).unwrap();
    assert_eq!(
        (s.ranges, s.lead),
        (vec![RowRange::new(12, 1).unwrap()], Some(12))
    );
}

/// A press on a disabled row focuses the table, reports the click's
/// selection, and the core answers with the selection it keeps (the W6-C
/// ruling, as the headless reference does).
fn a_press_on_a_disabled_row_focuses_the_table_and_the_core_keeps_the_selection() {
    let mut d = driver(machines(10, false));
    let id = table_of(&d);
    d.click_table_row(id, 1, Modifiers::NONE).unwrap();
    // Move the focus away, so the press must bring it back.
    let window = d.window(W).unwrap();
    window.makeFirstResponder(None);
    d.pump(SETTLE);
    assert!(!d.snapshot(id).unwrap().focused);
    d.click_table_row(id, 2, Modifiers::NONE).unwrap();
    d.pump(SETTLE);
    assert!(
        d.snapshot(id).unwrap().focused,
        "the press did not focus the table"
    );
    let s = d.table_selection(id).unwrap();
    assert_eq!(
        (s.ranges, s.lead),
        (vec![RowRange::new(1, 1).unwrap()], Some(1))
    );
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

/// Whether `view` is placed where the clip view shows it.
fn shown_in_clip(view: &NSView, table: &NSTableView) -> bool {
    let frame = view.convertRect_toView(view.bounds(), Some(table));
    let visible = table.visibleRect();
    frame.origin.y + frame.size.height > visible.origin.y
        && frame.origin.y < visible.origin.y + visible.size.height
}

/// A hosted field keeps its text, its focus and its marked text while its
/// row is out of view and other rows have taken the place it had; its view
/// stays in the window, outside the rows' clip, never hidden.
fn a_hosted_field_keeps_text_focus_and_marked_text_out_of_view() {
    let mut d = driver(notes(200));
    let id = table_of(&d);
    let table = table_view(&d, id);
    make_key(&mut d, W);
    let field = nth(&d, WidgetKind::TextInput, 2);
    d.perform(field, NativeAction::Focus);
    d.perform(field, NativeAction::SetText("kept".into()));
    d.pump(SETTLE);
    let text = |d: &MacosTestDriver| d.snapshot(field).and_then(|s| s.text);
    let focused = |d: &MacosTestDriver| d.snapshot(field).is_some_and(|s| s.focused);
    let view = d.view(field).unwrap();
    // Out of view and back: the text and the focus stay.
    d.scroll_table(id, 150).unwrap();
    assert!(!d.table_rows_in_view(id).unwrap().contains(&2));
    assert_eq!(text(&d).as_deref(), Some("kept"));
    assert!(focused(&d), "the focus left the field");
    assert!(
        !shown_in_clip(&view, &table),
        "the field shows over another row"
    );
    d.scroll_table(id, 0).unwrap();
    assert_eq!(text(&d).as_deref(), Some("kept"));
    assert!(focused(&d));
    assert!(
        shown_in_clip(&view, &table),
        "the field is not back in its cell"
    );
    // Marked text under way survives the same trip.
    d.compose_text(field, "かな").unwrap();
    assert_eq!(d.marked_text(field).as_deref(), Some("かな"));
    d.scroll_table(id, 150).unwrap();
    d.pump(SETTLE);
    // Its place is another row's now; the field is still there, composing.
    assert!(d.widget_ids().contains(&field), "the field went");
    let cell = table.viewAtColumn_row_makeIfNecessary(0, 152, false);
    assert!(cell.is_some(), "no row in the field's old place");
    assert_eq!(
        d.marked_text(field).as_deref(),
        Some("かな"),
        "the composition ended"
    );
    assert!(focused(&d));
    assert!(
        !view.isHiddenOrHasHiddenAncestor(),
        "a pinned host is never hidden"
    );
    assert!(view.window().is_some(), "a pinned host stays in the window");
    d.scroll_table(id, 0).unwrap();
    d.pump(SETTLE);
    assert_eq!(
        d.marked_text(field).as_deref(),
        Some("かな"),
        "the composition ended"
    );
    d.commit_composition(field, "仮名").unwrap();
    d.pump(SETTLE);
    assert_eq!(d.marked_text(field), None);
    assert_eq!(text(&d).as_deref(), Some("仮名"));
    assert!(focused(&d));
}

/// A row whose text changes keeps the field in it, the same native view with
/// what was typed there, in its place, and it takes the keyboard again.
fn a_hosted_field_stays_when_its_rows_text_changes() {
    let store = RowStore::new((0..20u32).map(|i| (i, 0u32)).collect());
    let rows = store.clone();
    let mut d = driver(
        App::new().window(
            Window::new("Notes", move || {
                Table::from_store(&rows, |r: &(u32, u32)| r.0)
                    .label("Notes")
                    .column(TableColumn::new("name", "Name", |r: &(u32, u32)| {
                        Cell::text(format!("Machine {} {}", r.0, r.1))
                    }))
                    .column(TableColumn::new("note", "Note", |_: &(u32, u32)| {
                        Cell::view(TextInput::new)
                    }))
                    .into()
            })
            .size(420.0, 400.0),
        ),
    );
    let table = table_view(&d, table_of(&d));
    make_key(&mut d, W);
    let field = nth(&d, WidgetKind::TextInput, 2);
    d.perform(field, NativeAction::Focus);
    d.perform(field, NativeAction::SetText("half a wo".into()));
    let other = nth(&d, WidgetKind::TextInput, 4);
    d.perform(other, NativeAction::Focus);
    d.pump(SETTLE);
    let view = d.view(field).unwrap();
    let place = view.convertRect_toView(view.bounds(), Some(&table));
    for n in 1..4 {
        store.update(2, |r| r.1 = n);
        d.pump(SETTLE);
        assert_eq!(nth(&d, WidgetKind::TextInput, 2), field, "another field");
        assert!(d.view(field).unwrap() == view, "another native view");
        let text = d.snapshot(field).and_then(|s| s.text);
        assert_eq!(text.as_deref(), Some("half a wo"));
        assert!(shown_in_clip(&view, &table) && view.window().is_some());
        let now = view.convertRect_toView(view.bounds(), Some(&table));
        assert_eq!(now, place, "the field moved");
    }
    d.perform(field, NativeAction::Focus);
    d.pump(SETTLE);
    assert!(d.snapshot(field).is_some_and(|s| s.focused));
}

/// Where `slider` is, a fraction of its width along, in the root's top-left
/// coordinates.
fn at(d: &MacosTestDriver, slider: WidgetId, part: f64) -> (f32, f32) {
    let view = d.view(slider).unwrap();
    let root = d.window(W).unwrap().contentView().unwrap();
    let bounds = view.bounds();
    let point = root.convertPoint_fromView(
        NSPoint::new(bounds.size.width * part, bounds.size.height / 2.0),
        Some(&view),
    );
    let y = if root.isFlipped() {
        point.y
    } else {
        root.bounds().size.height - point.y
    };
    (point.x as f32, y as f32)
}

/// A hosted slider held mid-drag holds its row (`RowHeld`) while the table
/// scrolls it out of view, and lets go when the drag ends; a press that
/// ends holds nothing.
fn a_hosted_slider_mid_drag_holds_its_row() {
    use aluminium_core::protocol::PointerButton::Primary;
    let mut d = driver(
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
    let id = table_of(&d);
    make_key(&mut d, W);
    let slider = nth(&d, WidgetKind::Slider, 1);
    // A press that ends: the row is free.
    let (x, y) = at(&d, slider, 0.5);
    d.pointer_down(W, x, y, Primary).unwrap();
    d.pointer_up(W, x, y, Primary).unwrap();
    d.pump(SETTLE);
    d.scroll_table(id, 150).unwrap();
    assert!(
        d.pump_until(Duration::from_secs(5), |d| !d
            .widget_ids()
            .contains(&slider)),
        "a press left the row held"
    );
    d.scroll_table(id, 0).unwrap();
    d.pump(SETTLE);
    // A drag under way: out of view, the slider stays.
    let slider = nth(&d, WidgetKind::Slider, 1);
    let (x0, y0) = at(&d, slider, 0.2);
    let (x1, _) = at(&d, slider, 0.6);
    d.pointer_down(W, x0, y0, Primary).unwrap();
    d.pointer_move(W, x1, y0).unwrap();
    d.pump(SETTLE);
    d.scroll_table(id, 150).unwrap();
    d.pump(SETTLE);
    assert!(!d.table_rows_in_view(id).unwrap().contains(&1));
    assert!(d.widget_ids().contains(&slider), "the dragged slider went");
    // The release lets go: the row goes with the others out of view.
    d.pointer_up(W, x1, y0, Primary).unwrap();
    assert!(
        d.pump_until(Duration::from_secs(5), |d| !d
            .widget_ids()
            .contains(&slider)),
        "the row was not let go"
    );
}

/// A slider that goes in the middle of its drag leaves its row held no longer
/// than to the release, and the drag of the one that is there next holds the
/// row again.
fn a_hosted_slider_that_goes_mid_drag_lets_go_of_its_row() {
    use aluminium_core::protocol::PointerButton::Primary;
    let there = signal(true);
    let mut d = driver(
        App::new().window(
            Window::new("Levels", move || {
                Table::new(|| (0..200u32).collect(), |i: &u32| *i)
                    .label("Levels")
                    .column(TableColumn::new("level", "Level", move |_: &u32| {
                        Cell::view(move || {
                            Dyn::new(move || match there.get() {
                                true => Slider::new(0.0, 100.0).into(),
                                false => Text::new("none").into(),
                            })
                        })
                    }))
                    .into()
            })
            .size(420.0, 400.0),
        ),
    );
    let id = table_of(&d);
    make_key(&mut d, W);
    let show = |d: &mut MacosTestDriver, on: bool| {
        there.set(on);
        let batch = d.core().flush();
        d.apply(batch);
        d.pump(SETTLE);
    };
    let slider = nth(&d, WidgetKind::Slider, 1);
    let (x0, y) = at(&d, slider, 0.2);
    let (x1, _) = at(&d, slider, 0.6);
    d.pointer_down(W, x0, y, Primary).unwrap();
    d.pointer_move(W, x1, y).unwrap();
    d.pump(SETTLE);
    show(&mut d, false);
    assert!(!d.widget_ids().contains(&slider));
    d.pointer_up(W, x1, y, Primary).unwrap();
    show(&mut d, true);
    // The next drag holds the row out of view, and its release lets go.
    let slider = nth(&d, WidgetKind::Slider, 1);
    d.pointer_down(W, x0, y, Primary).unwrap();
    d.pointer_move(W, x1, y).unwrap();
    d.pump(SETTLE);
    d.scroll_table(id, 150).unwrap();
    d.pump(SETTLE);
    assert!(!d.table_rows_in_view(id).unwrap().contains(&1));
    assert!(d.widget_ids().contains(&slider), "the row was not held");
    d.pointer_up(W, x1, y, Primary).unwrap();
    assert!(
        d.pump_until(Duration::from_secs(5), |d| !d
            .widget_ids()
            .contains(&slider)),
        "the row was not let go"
    );
}

/// AppKit's accessibility API as a client uses it, the legacy calls an
/// assistive app's requests arrive as.
fn ax(element: &AnyObject, attribute: &str) -> Option<Retained<AnyObject>> {
    let name = NSString::from_str(attribute);
    // SAFETY: `accessibilityAttributeValue:` takes an attribute name and
    // returns an object or nil.
    unsafe { msg_send![element, accessibilityAttributeValue: &*name] }
}

fn ax_string(element: &AnyObject, attribute: &str) -> Option<String> {
    ax(element, attribute)?
        .downcast::<NSString>()
        .ok()
        .map(|s| s.to_string())
}

/// The text a client reads from a cell: its value, title or label, or its
/// first child's (the cell's text field).
fn cell_text(cell: &AnyObject) -> Option<String> {
    for attribute in ["AXValue", "AXTitle", "AXDescription"] {
        if let Some(s) = ax_string(cell, attribute).filter(|s| !s.is_empty()) {
            return Some(s);
        }
    }
    let children = ax(cell, "AXChildren")?.downcast::<NSArray>().ok()?;
    children.iter().find_map(|c| cell_text(&c))
}

/// §3.6, AppKit: the table's row count; the cell at row 5,000, column 0,
/// with no scrolling first; its label.
fn reaches_row_5000(d: &mut MacosTestDriver, id: WidgetId, role: &str) {
    let table = table_view(d, id);
    let element: &AnyObject = &table;
    assert_eq!(ax_string(element, "AXRole").as_deref(), Some(role));
    let rows = ax(element, "AXRows")
        .expect("AXRows")
        .downcast::<NSArray>()
        .expect("an array");
    assert_eq!(rows.count(), 10_000, "the row count");
    let before = d.table_rows_in_view(id).unwrap();
    assert_eq!(before.first(), Some(&0));
    let row = rows.objectAtIndex(5000);
    let text = cell_text(&row);
    // Also as a grid client asks, by column and row.
    let cell: Option<Retained<AnyObject>> = {
        let name = NSString::from_str("AXCellForColumnAndRow");
        let index =
            NSArray::from_retained_slice(&[NSNumber::new_usize(0), NSNumber::new_usize(5000)]);
        // SAFETY: a parameterized attribute taking an array of two numbers.
        unsafe { msg_send![element, accessibilityAttributeValue: &*name, forParameter: &*index] }
    };
    println!(
        "table a11y: role {role}, 10,000 rows, row 5000 reads {text:?}; \
         AXCellForColumnAndRow(0, 5000) reads {:?}",
        cell.as_deref().and_then(cell_text)
    );
    assert_eq!(text.as_deref(), Some("Machine 5000"), "row 5000's text");
    // No scrolling happened.
    assert_eq!(d.table_rows_in_view(id).unwrap(), before);
}

fn accessibility_reaches_row_5000_of_a_table() {
    let mut d = driver(machines(10_000, false));
    let id = table_of(&d);
    reaches_row_5000(&mut d, id, "AXTable");
}

fn accessibility_reaches_row_5000_of_a_list() {
    let mut d = driver(
        App::new().window(
            Window::new("Machines", || {
                List::new(
                    || (0..10_000u32).collect(),
                    |i: &u32| *i,
                    |i: &u32| ListRow::new(format!("Machine {i}")),
                )
                .label("Machines")
                .build_rows(BuildRows::Visible)
                .into()
            })
            .size(420.0, 400.0),
        ),
    );
    let id = table_of(&d);
    reaches_row_5000(&mut d, id, "AXList");
}

/// A list's one column spans the list, however wide its window is: its
/// rows' text and accessories are not cut short (`gallery.lists-virtual`
/// had its labels truncated after a few letters).
fn a_lists_one_column_spans_the_list() {
    let mut d = driver(
        App::new().window(
            Window::new("Machines", || {
                List::new(
                    || (0..50u32).collect(),
                    |i: &u32| *i,
                    |i: &u32| ListRow::new(format!("Machine {i}")),
                )
                .label("Machines")
                .build_rows(BuildRows::Visible)
                .into()
            })
            .size(420.0, 400.0),
        ),
    );
    let id = table_of(&d);
    let spans = |d: &MacosTestDriver| {
        let table = table_view(d, id);
        let clip = table.enclosingScrollView().unwrap().contentView().bounds();
        let column = table.rectOfColumn(0);
        // The style's padding at both sides, and the rest the column's.
        (column.origin.x * 2.0 + column.size.width, clip.size.width)
    };
    let (column, clip) = spans(&d);
    assert!(
        (column - clip).abs() < 0.5,
        "a column of {column} in {clip}"
    );
    // Wider: the column follows.
    d.window(W)
        .unwrap()
        .setContentSize(objc2_foundation::NSSize::new(640.0, 400.0));
    d.pump(SETTLE);
    let (column, clip) = spans(&d);
    assert!(clip > 600.0, "the list did not widen: {clip}");
    assert!(
        (column - clip).abs() < 0.5,
        "a column of {column} in {clip}"
    );
}

/// In AppKit's own style each cell's text starts where its header's title
/// does, as in a native table (the text sat 8 points right of the titles).
/// Read from the pixels drawn: the first ink in each column, in the header
/// and in the first row.
fn cell_text_lines_up_under_the_header_titles() {
    // The gallery's processes (`gallery.tables`): a text column, then
    // number columns 88 points wide, sorted by one. In AppKit's style and
    // a design kit's drawn look (`gallery.tables-kit`). Text lines up at
    // its title's leading edge, a number at its title's trailing edge.
    for (kit, appearance) in [
        (false, WindowAppearance::Light),
        (false, WindowAppearance::Dark),
        (true, WindowAppearance::Light),
        (true, WindowAppearance::Dark),
    ] {
        // Shown in a window already up, at a fixed height, as the gallery
        // shows its tables page: AppKit makes the first cells before the
        // columns have their widths.
        let app = App::new().window(
            Window::new("Processes", move || {
                let shown = signal(false);
                SHOWN.with(|slot| slot.set(Some(shown)));
                let number = |id: &str, title: &str, f: fn(u32) -> String| {
                    TableColumn::new(id, title, move |i: &u32| Cell::number(f(*i)))
                        .width(TableColumnWidth::Fixed(Length::Points(88.0)))
                        .sort_by(|a: &u32, b: &u32| a.cmp(b))
                };
                let table = move || {
                    Table::new(|| (0..50u32).collect(), |i: &u32| *i)
                        .label("Processes")
                        .column(
                            TableColumn::new("name", "Name", |i: &u32| {
                                Cell::text(format!("Notes Helper {i}"))
                            })
                            .sort_by(|a: &u32, b: &u32| a.cmp(b)),
                        )
                        .column(number("pid", "PID", |i| (i * 1000 + 127).to_string()))
                        .column(number("cpu", "% CPU", |i| format!("{}.9", 99 - i % 90)))
                        .column(number("memory", "Memory", |i| {
                            format!("{} MB", 837 + i * 1432)
                        }))
                        .sort(signal(Some(SortOrder::descending("cpu"))))
                        .into()
                };
                let table = move || -> View {
                    if kit {
                        aluminium_core::theme::ThemeScope::new_with(
                            aluminium_core::theme::DesignKit::aluminium().build(),
                            table,
                        )
                        .into()
                    } else {
                        table()
                    }
                };
                aluminium_core::view::show(
                    move || shown.get(),
                    move || {
                        Column::new()
                            .height(320.0)
                            .min_height(320.0)
                            .child(table())
                            .into()
                    },
                )
            })
            .appearance(appearance)
            .size(640.0, 400.0),
        );
        let mut d = driver(app);
        d.pump(SETTLE);
        SHOWN
            .with(std::cell::Cell::get)
            .expect("the window was built")
            .set(true);
        let batch = d.core().flush();
        d.apply(batch);
        d.pump(SETTLE);
        let id = table_of(&d);
        assert_text_under_titles(&d, id, &format!("kit {kit}, {appearance:?}"));
        // Narrower and wider: the name column takes what is left, and the
        // rows' cells move with the titles (`gallery.tables` had them 12
        // points per column right of the titles).
        for width in [560.0, 720.0] {
            d.resize_window(W, width, 400.0).expect("resize");
            d.pump(SETTLE);
            let case = format!("kit {kit}, {appearance:?}, {width} wide");
            assert_text_under_titles(&d, id, &case);
        }
    }
}

thread_local! {
    static SHOWN: std::cell::Cell<Option<Signal<bool>>> = const { std::cell::Cell::new(None) };
}

/// Every column's cell text in row 0 lines up with its header title: at
/// the title's leading edge in the first (text) column, at its trailing
/// edge in the others (numbers).
fn assert_text_under_titles(d: &MacosTestDriver, id: WidgetId, case: &str) {
    let table = table_view(d, id);
    let scroll = table.enclosingScrollView().unwrap();
    assert!(scroll.isFlipped(), "bands are measured from the top");
    let header = table.headerView().expect("a header");
    let header_h = header.frame().size.height;
    let ink = Ink::of(&scroll);
    let row = scroll.convertRect_fromView(table.rectOfRow(0), Some(&table));
    let rows = (row.origin.y + 2.0, row.origin.y + row.size.height - 2.0);
    for (column, native) in table.tableColumns().iter().enumerate() {
        let rect = scroll.convertRect_fromView(table.rectOfColumn(column as isize), Some(&table));
        // Inside the column, clear of the separators at its edges and of a
        // sort mark.
        let mut xs = (rect.origin.x + 2.0, rect.origin.x + rect.size.width - 2.0);
        if table.indicatorImageInTableColumn(&native).is_some() {
            let bounds = header.headerRectOfColumn(column as isize);
            let mark = native.headerCell().sortIndicatorRectForBounds(bounds);
            let mark = scroll.convertRect_fromView(mark, Some(&header));
            xs.1 = xs.1.min(mark.origin.x - 1.0);
        }
        let trailing = column > 0;
        let (title, text) = if trailing {
            (ink.last(xs, (2.0, header_h - 2.0)), ink.last(xs, rows))
        } else {
            (ink.first(xs, (2.0, header_h - 2.0)), ink.first(xs, rows))
        };
        let (Some(title), Some(text)) = (title, text) else {
            panic!("{case}, column {column}: title at {title:?}, cell text at {text:?}");
        };
        assert!(
            (text - title).abs() <= 1.0,
            "{case}, column {column} ({}): text at {text}, title at {title}",
            if trailing { "trailing" } else { "leading" }
        );
    }
}

/// Whether `view` draws in a dark appearance.
fn is_dark(view: &NSView) -> bool {
    use objc2_app_kit::{
        NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    };
    // SAFETY: AppKit's constant appearance names.
    let (light, dark) = unsafe { (NSAppearanceNameAqua, NSAppearanceNameDarkAqua) };
    view.effectiveAppearance()
        .bestMatchFromAppearancesWithNames(&NSArray::from_slice(&[light, dark]))
        .is_some_and(|name| &*name == dark)
}

/// A view as drawn (`cacheDisplay`, as the visual snapshots capture it),
/// read for ink: pixels that contrast with its background, whether that is
/// light or dark, in points from its top-left corner.
struct Ink {
    rep: Retained<objc2_app_kit::NSBitmapImageRep>,
    scale: f64,
    /// Whether the view's appearance is dark.
    dark: bool,
    /// The brightness most of the view has.
    background: f64,
}

impl Ink {
    fn of(view: &NSView) -> Self {
        let bounds = view.bounds();
        let rep = view
            .bitmapImageRepForCachingDisplayInRect(bounds)
            .expect("a bitmap");
        view.cacheDisplayInRect_toBitmapImageRep(bounds, &rep);
        let scale = rep.pixelsWide() as f64 / bounds.size.width;
        let mut ink = Self {
            rep,
            scale,
            dark: is_dark(view),
            background: 1.0,
        };
        let mut counts = [0u32; 256];
        for x in (0..ink.rep.pixelsWide()).step_by(3) {
            for y in (0..ink.rep.pixelsHigh()).step_by(3) {
                if let Some(b) = ink.brightness(x, y) {
                    counts[(b * 255.0).round() as usize] += 1;
                }
            }
        }
        let most = (0..256).max_by_key(|&b| counts[b]).expect("256 levels");
        ink.background = most as f64 / 255.0;
        ink
    }

    /// The first column of `xs` with ink in the band `ys`.
    fn first(&self, xs: (f64, f64), ys: (f64, f64)) -> Option<f64> {
        let px = |v: f64| (v * self.scale).round() as isize;
        for x in px(xs.0)..px(xs.1) {
            for y in px(ys.0)..px(ys.1) {
                if self.contrast(x, y)? > 0.5 {
                    return Some(x as f64 / self.scale);
                }
            }
        }
        None
    }

    /// The last column of `xs` with ink in the band `ys`.
    fn last(&self, xs: (f64, f64), ys: (f64, f64)) -> Option<f64> {
        let px = |v: f64| (v * self.scale).round() as isize;
        for x in (px(xs.0)..px(xs.1)).rev() {
            for y in px(ys.0)..px(ys.1) {
                if self.contrast(x, y)? > 0.5 {
                    return Some((x + 1) as f64 / self.scale);
                }
            }
        }
        None
    }

    /// How far a pixel's brightness is from the background's, 0 to 1.
    fn contrast(&self, x: isize, y: isize) -> Option<f64> {
        Some((self.brightness(x, y)? - self.background).abs())
    }

    /// A pixel's brightness over white, or over black in a dark view (a
    /// transparent pixel is no ink).
    fn brightness(&self, x: isize, y: isize) -> Option<f64> {
        let colour = self.rep.colorAtX_y(x, y)?;
        let colour = colour.colorUsingColorSpace(&objc2_app_kit::NSColorSpace::sRGBColorSpace())?;
        let alpha = colour.alphaComponent();
        let behind = if self.dark { 0.0 } else { 1.0 };
        Some(colour.brightnessComponent() * alpha + behind * (1.0 - alpha))
    }

    /// The contrast of the pixel at a point of the view.
    fn contrast_at(&self, x: f64, y: f64) -> f64 {
        self.contrast((x * self.scale) as isize, (y * self.scale) as isize)
            .expect("a pixel of the view")
    }

    /// The first column of `xs` with a pixel in the band `ys` whose
    /// brightness is more than `by` from the one at its height at `like`.
    fn first_unlike(&self, xs: (f64, f64), ys: (f64, f64), like: f64, by: f64) -> Option<f64> {
        let px = |v: f64| (v * self.scale).round() as isize;
        for x in px(xs.0)..px(xs.1) {
            for y in px(ys.0)..px(ys.1) {
                if (self.brightness(x, y)? - self.brightness(px(like), y)?).abs() > by {
                    return Some(x as f64 / self.scale);
                }
            }
        }
        None
    }
}

/// With opaque materials (the visual snapshots' setting), rows scrolled
/// under the header do not show through it (`gallery.tables-scrolled`
/// had the rows' text drawn over the titles).
fn rows_scrolled_under_the_header_do_not_show_through() {
    for appearance in [WindowAppearance::Light, WindowAppearance::Dark] {
        rows_do_not_show_through(appearance);
    }
}

fn rows_do_not_show_through(appearance: WindowAppearance) {
    std::env::set_var("ALUMINIUM_TEST_OPAQUE_MATERIALS", "1");
    let mut d = driver(fixed_machines(appearance));
    let id = table_of(&d);
    d.scroll_table(id, 100).unwrap();
    d.pump(SETTLE);
    let table = table_view(&d, id);
    let scroll = table.enclosingScrollView().unwrap();
    let header_h = table.headerView().expect("a header").frame().size.height;
    let ink = Ink::of(&scroll);
    std::env::remove_var("ALUMINIUM_TEST_OPAQUE_MATERIALS");
    let name = scroll.convertRect_fromView(table.rectOfColumn(0), Some(&table));
    let ys = (1.0, header_h - 1.0);
    let title = ink
        .first((name.origin.x + 2.0, name.origin.x + name.size.width), ys)
        .expect("the title");
    // Past "Name", where a row's "Machine 1xx" runs on: the header only.
    // A row's text through the header is faint, so any trace counts: a pixel
    // unlike the header's at the same height past the last column, where no
    // row has text. (The header's own lines cross both.)
    let last = scroll.convertRect_fromView(
        table.rectOfColumn(table.numberOfColumns() - 1),
        Some(&table),
    );
    let blank = last.origin.x + last.size.width + 40.0;
    assert!(blank < scroll.bounds().size.width - 40.0, "no blank header");
    let off = ink.contrast_at(blank, header_h / 2.0);
    assert!(
        off < 0.05,
        "{appearance:?}: the header is {off} off the table's background"
    );
    let past = (title + 40.0, title + 70.0);
    let through = ink.first_unlike(past, ys, blank, 0.05);
    assert!(
        through.is_none(),
        "{appearance:?}: ink at {through:?} in the header, past its title at {title}"
    );
    // And the rows below the header still show (the header's background
    // stays behind the header).
    let below = (header_h + 4.0, header_h + 60.0);
    assert!(
        ink.first(
            (name.origin.x + 2.0, name.origin.x + name.size.width),
            below
        )
        .is_some(),
        "{appearance:?}: no row text below the header"
    );
}

/// With the system's legacy scroll bars (CI's runner shows them), the
/// table's scroll bars still overlay the rows: no column loses the width
/// a legacy scroll bar would take.
fn legacy_scroll_bars_take_no_column() {
    let mut d = driver(machines(200, false));
    let id = table_of(&d);
    let table = table_view(&d, id);
    let scroll = table.enclosingScrollView().unwrap();
    // As AppKit sets it when "Show scroll bars" is "Always".
    scroll.setScrollerStyle(NSScrollerStyle::Legacy);
    scroll.tile();
    d.pump(SETTLE);
    assert_eq!(scroll.scrollerStyle(), NSScrollerStyle::Overlay);
    let clip = scroll.contentView().bounds();
    assert_eq!(
        clip.size.width,
        scroll.frame().size.width,
        "the rows lost width"
    );
    let last = table.rectOfColumn(table.numberOfColumns() - 1);
    assert!(
        last.origin.x + last.size.width <= clip.size.width + 0.5,
        "the last column ends at {} in a clip {} wide",
        last.origin.x + last.size.width,
        clip.size.width
    );
    assert_eq!(d.table_rows_in_view(id).unwrap().first(), Some(&0));
}

/// The header is as tall as the core counts it (`theme::table_header_height`,
/// ruling A): the rows in view agree with the reference's.
fn the_header_is_as_tall_as_the_theme_says() {
    let d = driver(machines(200, false));
    let id = table_of(&d);
    let table = table_view(&d, id);
    let theme = d.core().theme_at(ThemePlace::Widget(id)).expect("a theme");
    let body = theme.type_style(TextRole::Body);
    let expected = aluminium_core::theme::table_header_height(theme.theme(), &body);
    let header = table.headerView().expect("a header").frame().size.height;
    assert_eq!(header, f64::from(expected));
}

/// A table under every theme and of every style.
fn styled(kit: bool, style: ListStyle) -> App {
    App::new().window(
        Window::new("Machines", move || {
            let table = move || {
                Table::new(|| (0..200u32).collect(), |i: &u32| *i)
                    .label("Machines")
                    .style(style)
                    .column(TableColumn::new("name", "Name", |i: &u32| {
                        Cell::text(format!("Machine {i}"))
                    }))
                    .column(TableColumn::new("cpu", "CPU", |i: &u32| {
                        Cell::number(format!("{}%", i % 100))
                    }))
                    .into()
            };
            match kit {
                true => aluminium_core::theme::ThemeScope::new_with(
                    aluminium_core::theme::DesignKit::aluminium().build(),
                    table,
                )
                .into(),
                false => table(),
            }
        })
        .size(420.0, 400.0),
    )
}

const STYLES: [ListStyle; 3] = [ListStyle::Plain, ListStyle::Pane, ListStyle::Sidebar];

/// The header is AppKit's own height and the rows are where a plain
/// `NSTableView` of the same style has them: at the start, and scrolled
/// back to the top (W6-BF: the header was 4 points taller than AppKit
/// draws it, so its line stood above its edge, where the scroll view drew
/// a second one, and the first row was 4 points hidden beneath it).
fn the_first_row_starts_under_the_header_as_in_a_plain_table() {
    // (the header's height, the clip view's origin, the first row's top
    // below the header), in the scroll view.
    let measure = |table: &NSTableView| {
        let scroll = table.enclosingScrollView().unwrap();
        let header = table.headerView().expect("a header").frame().size.height;
        let row = scroll.convertRect_fromView(table.rectOfRow(0), Some(table));
        (
            header,
            scroll.contentView().bounds().origin.y,
            row.origin.y - header,
        )
    };
    for (kit, style) in STYLES.into_iter().flat_map(|s| [(false, s), (true, s)]) {
        let mut d = driver(styled(kit, style));
        let id = table_of(&d);
        let table = table_view(&d, id);
        let plain = {
            let mtm = table.mtm();
            let plain = NSTableView::new(mtm);
            plain.setStyle(table.style());
            plain.setIntercellSpacing(table.intercellSpacing());
            // As many columns: AppKit starts an inset table's rows 5
            // points down with several, 10 with one.
            for _ in 0..table.numberOfColumns() {
                plain.addTableColumn(&objc2_app_kit::NSTableColumn::new(mtm));
            }
            // SAFETY: the source is the live table's own, which answers
            // from its rows; it is taken off below.
            unsafe { plain.setDataSource(table.dataSource().as_deref()) };
            let scroll = NSScrollView::new(mtm);
            scroll.setDocumentView(Some(&plain));
            scroll.setHasVerticalScroller(true);
            scroll.setFrame(table.enclosingScrollView().unwrap().frame());
            let root = d.root_view(W).unwrap();
            root.addSubview(&scroll);
            plain.reloadData();
            scroll.tile();
            d.pump(SETTLE);
            let found = measure(&plain);
            scroll.removeFromSuperview();
            // SAFETY: as above.
            unsafe { plain.setDataSource(None) };
            found
        };
        println!(
            "kit {kit}, {style:?}: plain {plain:?}, ours {:?}",
            measure(&table)
        );
        assert_eq!(measure(&table), plain, "kit {kit}, {style:?}: at the start");
        d.scroll_table(id, 100).unwrap();
        d.pump(SETTLE);
        assert_ne!(measure(&table).1, plain.1, "did not scroll");
        d.scroll_table(id, 0).unwrap();
        d.pump(SETTLE);
        assert_eq!(
            measure(&table),
            plain,
            "kit {kit}, {style:?}: scrolled back"
        );
    }
}

/// The flexible columns share the table's width in every style AppKit
/// draws, so the last one ends at its edge and nothing scrolls sideways,
/// in a wider window too.
fn flexible_columns_end_at_the_tables_edge() {
    for (kit, style) in STYLES.into_iter().flat_map(|s| [(false, s), (true, s)]) {
        let mut d = driver(styled(kit, style));
        let id = table_of(&d);
        let table = table_view(&d, id);
        for width in [420.0, 640.0, 333.0] {
            d.window(W)
                .unwrap()
                .setContentSize(objc2_foundation::NSSize::new(width, 400.0));
            d.pump(SETTLE);
            let clip = table.enclosingScrollView().unwrap().contentView().bounds();
            assert_eq!(clip.size.width, width, "the window");
            // The document is the columns and the style's padding.
            assert_eq!(
                table.frame().size.width,
                width,
                "kit {kit}, {style:?} at {width}"
            );
            // AppKit's padding is as wide after the last column as before
            // the first.
            let before = table.rectOfColumn(0).origin.x;
            let last = table.rectOfColumn(table.numberOfColumns() - 1);
            assert_eq!(
                last.origin.x + last.size.width + before,
                width,
                "kit {kit}, {style:?} at {width}: the last column's end"
            );
        }
    }
}

/// What a title needs is a default: the app's `max`, and a width restored
/// from before, win over it, also as the least that AppKit lets the user drag
/// to (W6-BF, round 2).
fn a_long_title_is_no_bound_for_its_column() {
    let points = |v: Option<f32>| v.map(Length::Points);
    for (min, max, kept, shown) in [
        (None, None, Some(60.0), 60.0),
        (None, Some(80.0), None, 80.0),
        (None, Some(80.0), Some(300.0), 80.0),
        (Some(90.0), None, Some(60.0), 90.0),
    ] {
        let at = format!("min {min:?}, max {max:?}, kept {kept:?}");
        let mut layout = TableLayout::default();
        layout.widths.extend(kept.map(|w| ("a".to_string(), w)));
        let width = TableColumnWidth::Flexible {
            min: points(min),
            ideal: None,
            max: points(max),
        };
        let mut d = driver(
            App::new().window(
                Window::new("Machines", move || {
                    let column = |id: &str, title: &str| {
                        TableColumn::new(id, title, |i: &u32| Cell::text(format!("Machine {i}")))
                    };
                    Table::new(|| (0..20u32).collect(), |i: &u32| *i)
                        .label("Machines")
                        .column(column("a", &"A long title ".repeat(4)).width(width))
                        .column(column("b", "B"))
                        .layout(signal(layout.clone()))
                        .into()
                })
                .size(600.0, 400.0),
            ),
        );
        d.pump(SETTLE);
        let column = &table_view(&d, table_of(&d)).tableColumns().to_vec()[0];
        assert_eq!(column.width(), shown, "{at}");
        assert_eq!(column.minWidth(), shown, "{at}: the least");
        assert_eq!(column.maxWidth() == 80.0, max.is_some(), "{at}: the most");
    }
}

/// `count` rows with a view in them whose text wraps in a narrow window.
fn wrapping(count: u32) -> App {
    App::new().window(
        Window::new("Notes", move || {
            Table::new(move || (0..count).collect(), |i: &u32| *i)
                .label("Notes")
                .column(TableColumn::new("note", "Note", |i: &u32| {
                    let text = format!("Machine {i} has a note of a good many words, so that it wraps onto several lines");
                    Cell::view(move || Text::new(text.clone()).wrap())
                }))
                .into()
        })
        .size(200.0, 400.0),
    )
}

/// Rows measured while a column was narrow, and gone since, do not keep
/// their heights when it is wide; the topmost row stays where it is on
/// screen (W6-BF).
fn a_resize_forgets_heights_and_keeps_the_topmost_row() {
    let mut d = driver(wrapping(300));
    let id = table_of(&d);
    let table = table_view(&d, id);
    d.scroll_table(id, 150).unwrap();
    d.pump(SETTLE);
    // Partly scrolled past.
    let mut at = table.visibleRect().origin;
    at.y += 7.0;
    table.scrollPoint(at);
    d.pump(SETTLE);
    let first = |d: &mut MacosTestDriver| {
        let frames = d.presented(id).unwrap();
        let row = &frames.last().expect("a frame").rows[0];
        (row.index, row.y, row.height)
    };
    let (index, y, tall) = first(&mut d);
    let before = table.frame().size.height;
    d.resize_window(W, 700.0, 400.0).unwrap();
    d.pump(SETTLE);
    let (index_after, y_after, low) = first(&mut d);
    let after = table.frame().size.height;
    println!("row {index} at {y}, {tall} tall; then {index_after} at {y_after}, {low} tall");
    println!("extent {before}, then {after}");
    assert!(y < 0.0, "the topmost row is cut");
    assert_eq!(index_after, index);
    assert!((y_after - y).abs() <= 1.0, "moved from {y} to {y_after}");
    assert!(low < tall, "the text wrapped before only");
    assert!(
        after <= 300.0 * f64::from(low) + 60.0,
        "{after} for 300 rows of {low}: heights of the old width"
    );
}

/// Give native view `id` the keyboard, as a click on it does.
fn focus(d: &MacosTestDriver, id: WidgetId) {
    let window = d.window(W).unwrap();
    let view: Retained<NSView> = match d.view(id).unwrap().downcast::<NSScrollView>() {
        Ok(scroll) => scroll.documentView().unwrap(),
        Err(view) => view,
    };
    assert!(window.makeFirstResponder(Some(&view)));
}

/// A row's detail, drawn by a label over the row, has the colour the row's
/// own second line would have: on the accent, on the grey selection of a
/// table without the focus, and on the grey one AppKit draws while the
/// window is not the key one. The app's own texts beside it keep theirs, also
/// where that is the very colour the kit gives a row's text in some state, and
/// in a row that is built again.
fn a_hosted_detail_reads_on_the_selection_drawn() {
    const OWN: [(&str, Color); 3] = [
        ("white", Color::Rgba(Rgba::rgb(255, 255, 255))),
        ("secondary", Color::System(SystemColor::SecondaryLabel)),
        ("label", Color::System(SystemColor::Label)),
    ];
    let selected = signal(Some(1u32));
    let mut d = driver(
        App::new().window(
            Window::new("Machines", move || {
                Column::new()
                    .child(TextInput::new())
                    .child(
                        List::new(
                            || (0..200u32).collect(),
                            |i: &u32| *i,
                            |i: &u32| {
                                let i = *i;
                                let own = |(name, color)| {
                                    View::from(Text::new(format!("{name} {i}")).color(color))
                                };
                                ListRow::new(format!("Machine {i}"))
                                    .detail(format!("detail {i}"))
                                    .accessory(Row::new().children(OWN.map(own)))
                            },
                        )
                        .label("Machines")
                        .selection(selected)
                        .build_rows(BuildRows::Visible),
                    )
                    .into()
            })
            .size(420.0, 400.0),
        ),
    );
    fn label(view: &NSView, text: &str) -> Option<Retained<objc2_app_kit::NSTextField>> {
        if let Some(field) = view.downcast_ref::<objc2_app_kit::NSTextField>() {
            return (field.stringValue().to_string() == text).then(|| field.retain());
        }
        view.subviews().iter().find_map(|v| label(&v, text))
    }
    let id = table_of(&d);
    let table = table_view(&d, id);
    let text = |i: u32| {
        label(&table, &format!("detail {i}"))
            .expect("a detail")
            .textColor()
    };
    let row = |i: isize| table.rowViewAtRow_makeIfNecessary(i, false).expect("a row");
    // The look's text on the accent (`alternateSelectedControlTextColor`),
    // which the core sends by value.
    let white = Some(objc2_app_kit::NSColor::colorWithSRGBRed_green_blue_alpha(
        1.0, 1.0, 1.0, 1.0,
    ));
    let dark = Some(objc2_app_kit::NSColor::labelColor());
    let rest = Some(objc2_app_kit::NSColor::secondaryLabelColor());
    let own = |at: &str| {
        for i in [1u32, 2] {
            let is = |name: &str| {
                label(&table, &format!("{name} {i}"))
                    .expect("a text")
                    .textColor()
            };
            assert_eq!(is("white"), white, "{at}: the app's white in row {i}");
            assert_eq!(
                is("secondary"),
                rest,
                "{at}: the app's secondary in row {i}"
            );
            assert_eq!(is("label"), dark, "{at}: the app's label colour in row {i}");
        }
    };
    make_key(&mut d, W);
    let field = nth(&d, WidgetKind::TextInput, 0);
    focus(&d, field);
    d.pump(SETTLE);
    assert!(!row(1).isEmphasized());
    assert_eq!((text(1), text(2)), (dark.clone(), rest.clone()), "no focus");
    own("no focus");
    focus(&d, id);
    d.pump(SETTLE);
    assert!(row(1).isEmphasized(), "the table has the focus");
    assert_eq!((text(1), text(2)), (white.clone(), rest.clone()), "focus");
    own("focus");
    // As AppKit tells the rows when the window stops being the key one.
    for i in 0..5 {
        row(i).setEmphasized(false);
    }
    assert_eq!((text(1), text(2)), (dark.clone(), rest.clone()), "inactive");
    own("inactive");
    // The app selects another row meanwhile.
    selected.set(Some(2));
    let batch = d.core().flush();
    d.apply(batch);
    d.pump(SETTLE);
    if !row(2).isEmphasized() {
        assert_eq!(
            (text(1), text(2)),
            (rest.clone(), dark.clone()),
            "moved, inactive"
        );
    }
    own("moved");
    for i in 0..5 {
        row(i).setEmphasized(true);
    }
    assert_eq!(
        (text(1), text(2)),
        (rest.clone(), white.clone()),
        "active again"
    );
    own("active again");
    // The rows go out of sight in the grey state, and are built again, in
    // views that showed others meanwhile.
    for i in 0..5 {
        row(i).setEmphasized(false);
    }
    for (to, seen) in [(150, false), (0, true)] {
        table.scrollRowToVisible(to);
        d.pump(SETTLE);
        assert_eq!(
            label(&table, "detail 2").is_some(),
            seen,
            "scrolled to {to}"
        );
    }
    for emphasized in [false, true] {
        row(2).setEmphasized(emphasized);
        let fill = if emphasized { &white } else { &dark };
        assert_eq!((text(1), &text(2)), (rest.clone(), fill), "built again");
        own("built again");
    }
}

/// A right click on a row asks for the row's menu (`RowMenuRequested`):
/// the core opens the menu the app gave the table, with the row.
fn a_context_click_asks_for_the_rows_menu() {
    let opened = signal(None::<u32>);
    let mut d = driver(
        App::new().window(
            Window::new("Machines", move || {
                Table::new(|| (0..50u32).collect(), |i: &u32| *i)
                    .label("Machines")
                    .column(TableColumn::new("name", "Name", |i: &u32| {
                        Cell::text(format!("Machine {i}"))
                    }))
                    .selection(signal(None::<u32>))
                    .context_menu(move |rows: Vec<u32>| {
                        let row = rows.first().copied();
                        Menu::new("Row").item(MenuItem::new("Open", move || opened.set(row)))
                    })
                    .into()
            })
            .size(420.0, 400.0),
        ),
    );
    let id = table_of(&d);
    let table = table_view(&d, id);
    make_key(&mut d, W);
    let rect = table.rectOfRow(4);
    let at = table.convertPoint_toView(
        NSPoint::new(rect.origin.x + 12.0, rect.origin.y + rect.size.height / 2.0),
        None,
    );
    d.respond_to_next_context_menu(Some(vec!["Open".into()]));
    let window = d.window(W).unwrap();
    let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        NSEventType::RightMouseDown,
        at,
        NSEventModifierFlags::empty(),
        0.0,
        window.windowNumber(),
        None,
        0,
        1,
        1.0,
    )
    .unwrap();
    window.sendEvent(&event);
    assert!(d.pump_until(Duration::from_secs(5), |_| opened.get().is_some()));
    assert_eq!(opened.get(), Some(4));
}

/// `Prop::Enabled(false)` disables the table: a click selects nothing, a
/// key moves nothing, and its snapshot reads disabled (the contract's
/// rule for any control; no component sends it to a table today).
fn a_disabled_table_takes_no_click_and_no_key() {
    use aluminium_core::protocol::{Mutation, Prop};
    let mut d = driver(machines(20, false));
    let id = table_of(&d);
    d.click_table_row(id, 4, Modifiers::NONE).unwrap();
    assert_eq!(d.table_selection(id).unwrap().lead, Some(4));
    d.apply(vec![Mutation::SetProp {
        id,
        prop: Prop::Enabled(false),
    }]);
    d.pump(SETTLE);
    assert!(!d.snapshot(id).unwrap().enabled, "the table reads enabled");
    d.click_table_row(id, 7, Modifiers::NONE).unwrap();
    d.key_press(W, Key::ArrowDown, Modifiers::NONE).unwrap();
    d.pump(SETTLE);
    let s = d.table_selection(id).unwrap();
    assert_eq!(
        (s.ranges, s.lead),
        (vec![RowRange::new(4, 1).unwrap()], Some(4))
    );
}

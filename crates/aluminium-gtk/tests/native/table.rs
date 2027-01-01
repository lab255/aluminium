//! Tables on GTK (W6-I, WAVE6.md §3.4–§3.6, §9.8): `GtkColumnView` and
//! `GtkListView` over the core's rows.
//!
//! Input is real: clicks, keys and the wheel are XTEST events the X server
//! delivers to the window, so each takes GTK's controllers as a user's
//! does; the scroll bar is dragged with the real pointer; a touchpad's
//! kinetic scroll is GTK's own deceleration, started through the scrolled
//! window's scroll controllers as a touchpad's events start it (Xvfb has no
//! touchpad). Accessibility is read over AT-SPI, as Orca reads it.
//!
//! Each test that drives input first proves the input reached the table (a
//! report the core heard, or GTK's adjustment moved), so a path that goes
//! nowhere fails rather than passing on nothing.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use aluminium_core::components::content::{
    Activation, BuildRows, Cell, List, ListRow, Table, TableColumn, TableColumnWidth,
};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Event, Key, Modifiers, RowRange, WidgetId, WidgetKind, WindowId};
use aluminium_core::theme::{Length, TextRole, ThemePlace};
use aluminium_core::tree::composite::{CompositeKind, Value};
use aluminium_core::tree::{NodeId, NodeKind, Op, WindowOptions};
use aluminium_core::{TextInput, UiCore};
use aluminium_gtk::GtkTestDriver;
use gtk4::prelude::*;

use crate::harness::Case;

#[allow(dead_code)]
pub const CASES: &[Case] = &[
    (
        "table_a_click_selects_and_focuses_the_table",
        a_click_selects_and_focuses_the_table,
    ),
    (
        "table_shift_click_extends_from_the_anchor_and_ctrl_click_toggles",
        shift_click_extends_from_the_anchor_and_ctrl_click_toggles,
    ),
    (
        "table_a_ctrl_click_beside_the_selection_moves_the_anchor_through_an_edit",
        a_ctrl_click_beside_the_selection_moves_the_anchor_through_an_edit,
    ),
    (
        "table_ctrl_space_toggles_the_lead_and_space_continues_a_typed_prefix",
        ctrl_space_toggles_the_lead_and_space_continues_a_typed_prefix,
    ),
    (
        "table_a_press_on_a_disabled_row_focuses_the_table_and_the_core_keeps_the_selection",
        a_press_on_a_disabled_row_focuses_the_table_and_the_core_keeps_the_selection,
    ),
    (
        "table_a_double_click_activates_its_row",
        a_double_click_activates_its_row,
    ),
    (
        "table_a_double_click_is_two_clicks_of_one_row",
        a_double_click_is_two_clicks_of_one_row,
    ),
    (
        "table_a_row_is_activated_at_the_release_on_it",
        a_row_is_activated_at_the_release_on_it,
    ),
    (
        "table_a_press_on_blank_space_is_no_first_click",
        a_press_on_blank_space_is_no_first_click,
    ),
    (
        "table_a_hosted_field_keeps_text_focus_and_preedit_out_of_view",
        a_hosted_field_keeps_text_focus_and_preedit_out_of_view,
    ),
    (
        "table_the_default_button_is_in_a_row_in_view",
        the_default_button_is_in_a_row_in_view,
    ),
    (
        "table_a_hosted_slider_mid_drag_holds_its_row",
        a_hosted_slider_mid_drag_holds_its_row,
    ),
    (
        "table_a_hosted_slider_that_goes_mid_drag_lets_go_of_its_row",
        a_hosted_slider_that_goes_mid_drag_lets_go_of_its_row,
    ),
    (
        "table_atspi_reaches_row_5000_of_a_table",
        atspi_reaches_row_5000_of_a_table,
    ),
    (
        "table_atspi_reaches_row_5000_of_a_list",
        atspi_reaches_row_5000_of_a_list,
    ),
    (
        "table_an_atspi_client_presses_a_row",
        an_atspi_client_presses_a_row,
    ),
    (
        "table_a_press_is_offered_while_it_does_something",
        a_press_is_offered_while_it_does_something,
    ),
    (
        "table_a_press_behind_a_dialog_is_refused",
        a_press_behind_a_dialog_is_refused,
    ),
    (
        "table_mounts_and_scrolls_at_every_size",
        mounts_and_scrolls_at_every_size,
    ),
    (
        "table_a_fling_through_100_000_rows_draws_no_placeholder_and_no_wrong_row",
        a_fling_through_100_000_rows_draws_no_placeholder_and_no_wrong_row,
    ),
    (
        "table_the_wheel_reaches_the_core",
        the_wheel_reaches_the_core,
    ),
    (
        "table_a_kinetic_touchpad_scroll_reaches_the_core_as_it_decelerates",
        a_kinetic_touchpad_scroll_reaches_the_core_as_it_decelerates,
    ),
    (
        "table_dragging_the_scroll_bar_reaches_the_core",
        dragging_the_scroll_bar_reaches_the_core,
    ),
    (
        "table_an_atspi_client_scrolling_the_bar_reaches_the_core",
        an_atspi_client_scrolling_the_bar_reaches_the_core,
    ),
    (
        "table_scrolls_and_selects_with_overlay_scrolling_off",
        scrolls_and_selects_with_overlay_scrolling_off,
    ),
    (
        "table_an_open_table_follows_the_scroll_bar_setting",
        an_open_table_follows_the_scroll_bar_setting,
    ),
    (
        "table_a_resize_forgets_heights_and_keeps_the_topmost_row",
        a_resize_forgets_heights_and_keeps_the_topmost_row,
    ),
    (
        "table_cell_text_lines_up_under_the_header_titles",
        cell_text_lines_up_under_the_header_titles,
    ),
    (
        "table_the_header_is_as_tall_as_the_theme_says",
        the_header_is_as_tall_as_the_theme_says,
    ),
    (
        "table_a_kits_header_titles_have_the_colour_it_gives",
        a_kits_header_titles_have_the_colour_it_gives,
    ),
    (
        "table_rows_are_as_tall_as_the_core_measured_them",
        rows_are_as_tall_as_the_core_measured_them,
    ),
    (
        "table_a_context_click_asks_for_the_rows_menu_and_the_focus_comes_back",
        a_context_click_asks_for_the_rows_menu_and_the_focus_comes_back,
    ),
    (
        "table_a_disabled_table_takes_no_click_and_no_key",
        a_disabled_table_takes_no_click_and_no_key,
    ),
    (
        "table_a_lists_one_column_spans_the_list",
        a_lists_one_column_spans_the_list,
    ),
    (
        "table_flexible_columns_share_the_width_left_and_rows_span_the_table",
        flexible_columns_share_the_width_left_and_rows_span_the_table,
    ),
    (
        "table_a_native_lists_rows_sit_as_the_composed_lists",
        a_native_lists_rows_sit_as_the_composed_lists,
    ),
    (
        "table_tables_switched_into_a_kit_settle_and_paint",
        tables_switched_into_a_kit_settle_and_paint,
    ),
];

const W: WindowId = WindowId(1);
const SETTLE: Duration = Duration::from_millis(300);

// ---------------------------------------------------------------------------
// Helpers

/// `count` rows titled "Machine <i>", with a CPU column of numbers; row 2
/// disabled.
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
            table = if multiple {
                table.multi_selection(signal(Vec::<u32>::new()))
            } else {
                table.selection(signal(None::<u32>))
            };
            table.into()
        })
        .size(420.0, 720.0),
    )
}

/// A list of `count` rows, only the visible ones built (a native list).
fn list(count: u32) -> App {
    App::new().window(
        Window::new("Machines", move || {
            List::new(
                move || (0..count).collect(),
                |i: &u32| *i,
                |i: &u32| ListRow::new(format!("Machine {i}")),
            )
            .label("Machines")
            .build_rows(BuildRows::Visible)
            .into()
        })
        .size(420.0, 400.0),
    )
}

fn boot(app: App) -> GtkTestDriver {
    let mut driver = GtkTestDriver::new(app).expect("GTK driver");
    driver.pump(SETTLE);
    driver
}

/// The `n`th widget of `kind`, by id.
fn nth(driver: &GtkTestDriver, kind: WidgetKind, n: usize) -> WidgetId {
    let mut found: Vec<WidgetId> = driver
        .widgets()
        .into_iter()
        .filter(|(_, k)| *k == kind)
        .map(|(id, _)| id)
        .collect();
    found.sort();
    *found
        .get(n)
        .unwrap_or_else(|| panic!("no {kind:?} #{n}: {found:?}"))
}

fn table_of(driver: &GtkTestDriver) -> WidgetId {
    nth(driver, WidgetKind::Table, 0)
}

fn pump_until(
    driver: &mut GtkTestDriver,
    max: Duration,
    mut done: impl FnMut(&mut GtkTestDriver) -> bool,
) -> bool {
    let start = Instant::now();
    loop {
        if done(driver) {
            return true;
        }
        if start.elapsed() > max {
            return false;
        }
        driver.pump(Duration::from_millis(20));
    }
}

fn selection(d: &GtkTestDriver, id: WidgetId) -> (Vec<RowRange>, Option<u32>) {
    let s = d.table_selection(id).unwrap();
    (s.ranges, s.lead)
}

fn has(d: &GtkTestDriver, id: WidgetId, row: u32) -> bool {
    selection(d, id)
        .0
        .iter()
        .any(|r| (r.first..r.first + r.count).contains(&row))
}

fn range(first: u32, count: u32) -> RowRange {
    RowRange::new(first, count).unwrap()
}

fn focused(d: &GtkTestDriver, id: WidgetId) -> bool {
    d.snapshot(id).is_some_and(|s| s.focused)
}

/// The `RowSelectionChanged` reports the core heard since the last call.
fn selection_reports(d: &mut GtkTestDriver, id: WidgetId) -> usize {
    let n = d
        .events()
        .iter()
        .filter(|e| matches!(e, Event::RowSelectionChanged { id: t, .. } if *t == id))
        .count();
    d.clear_events();
    n
}

/// The first row of the `RowsVisible` requests the core heard since the
/// last call (the row step's report of what is in view).
fn visible_reports(d: &mut GtkTestDriver, id: WidgetId) -> Vec<u32> {
    let firsts = d
        .events()
        .iter()
        .filter_map(|e| match e {
            Event::RowsVisible { id: t, rows, .. } if *t == id => Some(rows.first),
            _ => None,
        })
        .collect();
    d.clear_events();
    firsts
}

/// Every frame presented since the last call holds the rows it shows, each
/// the right one: no placeholder (§2.1: the rows in view arrive in the
/// reply to `RowsVisible`, before GTK paints) and no wrong row. Read back
/// from the cells GTK laid out when each frame was painted.
fn assert_frames_whole(driver: &mut GtkTestDriver, id: WidgetId) -> usize {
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

/// This thread's CPU time: what the timing numbers quote, since the
/// machine's load stretches wall time (W6-E, W6-P).
fn thread_cpu() -> Duration {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: a valid clock id and a pointer to a live timespec.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
    Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
}

fn renders(frames: Vec<aluminium_core::inspect::FrameTime>) -> Vec<Duration> {
    let mut times: Vec<Duration> = frames.iter().map(|f| f.render).collect();
    times.sort();
    times
}

// ---------------------------------------------------------------------------
// Selection and activation (§3.5)

/// A real click on a row selects it, focuses the table and is reported.
fn a_click_selects_and_focuses_the_table() {
    let mut d = boot(machines(50, false));
    let id = table_of(&d);
    assert!(!focused(&d, id));
    d.clear_events();
    d.click_table_row(id, 5, Modifiers::NONE).unwrap();
    assert!(
        selection_reports(&mut d, id) >= 1,
        "the click reached no one: no RowSelectionChanged"
    );
    assert_eq!(selection(&d, id), (vec![range(5, 1)], Some(5)));
    assert!(focused(&d, id), "the click did not focus the table");
}

/// Shift-click extends from the anchor; Ctrl-click (GNOME's toggle) adds a
/// row apart and moves the anchor, and takes a selected row out.
fn shift_click_extends_from_the_anchor_and_ctrl_click_toggles() {
    let mut d = boot(machines(50, true));
    let id = table_of(&d);
    d.clear_events();
    // Row 2 is disabled: the rows here keep clear of it.
    d.click_table_row(id, 3, Modifiers::NONE).unwrap();
    assert!(
        selection_reports(&mut d, id) >= 1,
        "the click reached no one"
    );
    d.click_table_row(id, 5, Modifiers::SHIFT).unwrap();
    assert_eq!(selection(&d, id), (vec![range(3, 3)], Some(5)));
    d.click_table_row(id, 7, Modifiers::CONTROL).unwrap();
    assert!(has(&d, id, 7) && has(&d, id, 3), "Ctrl-click adds a row");
    assert!(!has(&d, id, 6));
    d.click_table_row(id, 9, Modifiers::SHIFT).unwrap();
    // From the anchor the Ctrl-click moved to (7), not the first (3).
    assert!(
        has(&d, id, 7) && has(&d, id, 8) && has(&d, id, 9) && !has(&d, id, 6),
        "{:?}",
        selection(&d, id)
    );
    assert_eq!(d.table_selection(id).unwrap().lead, Some(9));
    d.click_table_row(id, 8, Modifiers::CONTROL).unwrap();
    assert!(!has(&d, id, 8), "Ctrl-click takes a selected row out");
    assert!(has(&d, id, 7) && has(&d, id, 9));
}

/// §3.5 on GNOME: Ctrl-Space toggles the lead row in a multiple selection;
/// Space alone selects nothing (GTK's own Space would) and continues a
/// typed prefix.
fn ctrl_space_toggles_the_lead_and_space_continues_a_typed_prefix() {
    let mut d = boot(machines(50, true));
    let id = table_of(&d);
    d.click_table_row(id, 4, Modifiers::NONE).unwrap();
    // Ctrl-click adds row 6 and makes it the lead.
    d.click_table_row(id, 6, Modifiers::CONTROL).unwrap();
    assert_eq!(selection(&d, id), (vec![range(4, 1), range(6, 1)], Some(6)));
    d.clear_events();
    d.key_press(W, Key::Space, Modifiers::CONTROL);
    d.pump(SETTLE);
    assert!(
        d.events().iter().any(|e| matches!(
            e,
            Event::RowSelectIntent { id: t, .. } if *t == id
        )),
        "Ctrl-Space reached no one"
    );
    assert!(
        has(&d, id, 4) && !has(&d, id, 6),
        "Ctrl-Space took the lead out"
    );
    assert_eq!(
        d.table_selection(id).unwrap().lead,
        Some(6),
        "the lead stays"
    );
    d.key_press(W, Key::Space, Modifiers::CONTROL);
    d.pump(SETTLE);
    assert!(has(&d, id, 4) && has(&d, id, 6), "Ctrl-Space put it back");
    // Space alone: nothing.
    let before = selection(&d, id);
    d.key_press(W, Key::Space, Modifiers::NONE);
    d.pump(SETTLE);
    assert_eq!(
        selection(&d, id),
        before,
        "Space alone changed the selection"
    );
    // Typed, it is part of the prefix: "machine 12" finds row 12.
    for c in "machine".chars() {
        d.key_press(W, Key::Character(c), Modifiers::NONE);
    }
    d.key_press(W, Key::Space, Modifiers::NONE);
    d.key_press(W, Key::Character('1'), Modifiers::NONE);
    d.key_press(W, Key::Character('2'), Modifiers::NONE);
    d.pump(SETTLE);
    assert_eq!(selection(&d, id), (vec![range(12, 1)], Some(12)));
}

/// A press on a disabled row focuses the table, reports the click's
/// selection, and the core answers with the selection it keeps (the W6-C
/// ruling, as the headless reference does).
fn a_press_on_a_disabled_row_focuses_the_table_and_the_core_keeps_the_selection() {
    let mut d = boot(machines(10, false));
    let id = table_of(&d);
    d.click_table_row(id, 1, Modifiers::NONE).unwrap();
    assert_eq!(selection(&d, id), (vec![range(1, 1)], Some(1)));
    // Move the focus away, so the press must bring it back.
    let window = d.window(W).unwrap();
    gtk4::prelude::GtkWindowExt::set_focus(&window, None::<&gtk4::Widget>);
    d.pump(SETTLE);
    assert!(!focused(&d, id));
    d.clear_events();
    d.click_table_row(id, 2, Modifiers::NONE).unwrap();
    assert!(
        selection_reports(&mut d, id) >= 1,
        "the press on the disabled row reached no one"
    );
    assert!(focused(&d, id), "the press did not focus the table");
    assert_eq!(selection(&d, id), (vec![range(1, 1)], Some(1)));
}

/// A double click activates its row once (`RowsActivated`), as it was at
/// the click; a single click does not.
fn a_double_click_activates_its_row() {
    let activated = Rc::new(RefCell::new(Vec::<u32>::new()));
    let heard = activated.clone();
    let mut d = boot(
        App::new().window(
            Window::new("Machines", move || {
                let heard = heard.clone();
                Table::new(|| (0..50u32).collect(), |i: &u32| *i)
                    .label("Machines")
                    .column(TableColumn::new("name", "Name", |i: &u32| {
                        Cell::text(format!("Machine {i}"))
                    }))
                    .selection(signal(None::<u32>))
                    .on_activate(move |rows: Vec<u32>| heard.borrow_mut().extend(rows))
                    .into()
            })
            .size(420.0, 400.0),
        ),
    );
    let id = table_of(&d);
    d.click_table_row(id, 6, Modifiers::NONE).unwrap();
    d.pump(SETTLE);
    assert!(activated.borrow().is_empty(), "a single click activated");
    assert_eq!(
        selection(&d, id).0,
        vec![range(6, 1)],
        "the click reached it"
    );
    d.click_table_row_with(id, 6, Modifiers::NONE, 1, 2)
        .unwrap();
    assert!(pump_until(&mut d, Duration::from_secs(3), |_| !activated
        .borrow()
        .is_empty()));
    assert_eq!(*activated.borrow(), vec![6]);
}

/// A Ctrl-click next to the selected row makes one range of the two, and
/// its row is where a Shift-click extends from, also once an edit has made
/// GTK take the model's anchor.
fn a_ctrl_click_beside_the_selection_moves_the_anchor_through_an_edit() {
    let more = Rc::new(RefCell::new(None::<Signal<Vec<u32>>>));
    let given = more.clone();
    let mut d = boot(
        App::new().window(
            Window::new("Machines", move || {
                let rows = signal((0..20u32).collect::<Vec<_>>());
                *given.borrow_mut() = Some(rows);
                Table::new(move || rows.get(), |i: &u32| *i)
                    .label("Machines")
                    .column(TableColumn::new("name", "Name", |i: &u32| {
                        Cell::text(format!("Machine {i}"))
                    }))
                    .multi_selection(signal(Vec::<u32>::new()))
                    .into()
            })
            .size(420.0, 400.0),
        ),
    );
    let id = table_of(&d);
    d.click_table_row(id, 3, Modifiers::NONE).unwrap();
    d.click_table_row(id, 4, Modifiers::CONTROL).unwrap();
    assert_eq!(selection(&d, id), (vec![range(3, 2)], Some(4)));
    let rows = more.borrow().expect("built");
    rows.update(|rows| {
        rows.remove(0);
    });
    d.flush();
    d.pump(SETTLE);
    assert_eq!(selection(&d, id), (vec![range(2, 2)], Some(3)));
    d.click_table_row(id, 6, Modifiers::SHIFT).unwrap();
    assert_eq!(selection(&d, id), (vec![range(3, 4)], Some(6)));
}

/// Between two clicks the app takes the row out, and another one comes
/// under the pointer: the second click selects that one, and does not
/// activate it. Without the edit the same two clicks activate the row.
fn a_double_click_is_two_clicks_of_one_row() {
    for removed in [false, true] {
        let activated = Rc::new(RefCell::new(Vec::new()));
        let heard = activated.clone();
        let list = Rc::new(RefCell::new(None::<Signal<Vec<u32>>>));
        let given = list.clone();
        let mut d = boot(
            App::new().window(
                Window::new("Machines", move || {
                    let rows = signal((0..10u32).collect::<Vec<_>>());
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
        // Two clicks with a pause between them are a double click here.
        let settings = gtk4::Settings::default().expect("settings");
        let usual = settings.gtk_double_click_time();
        settings.set_gtk_double_click_time(10_000);
        d.click_table_row(id, 5, Modifiers::NONE).unwrap();
        if removed {
            let rows = list.borrow().expect("built");
            rows.update(|rows| rows.retain(|r| *r != 5));
            d.flush();
        }
        d.pump(SETTLE);
        let title = d.table_rows(id).unwrap()[5].title.clone();
        assert_eq!(title, format!("Machine {}", 5 + u32::from(removed)));
        d.click_table_row(id, 5, Modifiers::NONE).unwrap();
        d.pump(SETTLE);
        settings.set_gtk_double_click_time(usual);
        let expected: &[u32] = if removed { &[] } else { &[5] };
        assert_eq!(*activated.borrow(), expected, "removed: {removed}");
        assert_eq!(selection(&d, id), (vec![range(5, 1)], Some(5)));
    }
}

/// `count` rows whose activations go to `activated`, and their signal.
fn activating(
    count: u32,
    activation: Activation,
    activated: &Rc<RefCell<Vec<u32>>>,
) -> (GtkTestDriver, Signal<Vec<u32>>) {
    let heard = activated.clone();
    let list = Rc::new(RefCell::new(None::<Signal<Vec<u32>>>));
    let given = list.clone();
    let d = boot(
        App::new().window(
            Window::new("Machines", move || {
                let rows = signal((0..count).collect::<Vec<_>>());
                *given.borrow_mut() = Some(rows);
                let heard = heard.clone();
                Table::new(move || rows.get(), |i: &u32| *i)
                    .label("Machines")
                    .column(TableColumn::new("name", "Name", |i: &u32| {
                        Cell::text(format!("Machine {i}"))
                    }))
                    .selection(signal(None::<u32>))
                    .activation(activation)
                    .on_activate(move |rows: Vec<u32>| heard.borrow_mut().extend(rows))
                    .into()
            })
            .size(420.0, 400.0),
        ),
    );
    let rows = list.borrow().expect("built");
    (d, rows)
}

/// With one click to activate, the app hears of it at the release: never
/// while the button is down, and not if the pointer has gone to another row
/// or the row pressed is not there any more.
fn a_row_is_activated_at_the_release_on_it() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Meanwhile {
        Nothing,
        Drag,
        Remove,
        Replace,
        Move,
    }
    use Meanwhile::*;
    // GTK selects at the release: the first round finds the row there.
    let mut under = None;
    for meanwhile in [Nothing, Drag, Remove, Replace, Move] {
        let activated = Rc::new(RefCell::new(Vec::new()));
        let (mut d, rows) = activating(12, Activation::SingleClick, &activated);
        let id = table_of(&d);
        let view = d.table_scrolled(id).unwrap();
        let point = |d: &mut GtkTestDriver, y: f32| {
            d.pointer_move_over(view.upcast_ref(), 12.0, y).unwrap();
        };
        point(&mut d, 115.0);
        d.pointer_button(1, true).unwrap();
        d.pump(SETTLE);
        assert_eq!(*activated.borrow(), [0u32; 0], "the button is down");
        let at = under.map_or(0, |row: u32| row as usize);
        match meanwhile {
            Nothing => {}
            Drag => point(&mut d, 200.0),
            Remove => rows.update(|v| {
                v.remove(at);
            }),
            Replace => rows.update(|v| v[at] = 91),
            Move => rows.update(|v| v.swap(at, 8)),
        }
        d.flush();
        d.pump(SETTLE);
        assert_eq!(*activated.borrow(), [0u32; 0], "the button is down");
        d.pointer_button(1, false).unwrap();
        d.pump(SETTLE);
        if meanwhile == Nothing {
            let row = selection(&d, id).1.expect("the click hit no row");
            assert!((1..8).contains(&row), "row {row} is under the pointer");
            assert_eq!(*activated.borrow(), [row]);
            under = Some(row);
        } else {
            assert_eq!(*activated.borrow(), [0u32; 0], "{meanwhile:?}");
        }
    }
}

/// A press on the blank space below the rows, and rows come under the
/// pointer before the next one: GTK counts two, the row was clicked once.
fn a_press_on_blank_space_is_no_first_click() {
    let activated = Rc::new(RefCell::new(Vec::new()));
    let (mut d, rows) = activating(1, Activation::DoubleClick, &activated);
    let id = table_of(&d);
    let settings = gtk4::Settings::default().expect("settings");
    let usual = settings.gtk_double_click_time();
    settings.set_gtk_double_click_time(10_000);
    let view = d.table_scrolled(id).unwrap();
    let click = |d: &mut GtkTestDriver| {
        d.pointer_move_over(view.upcast_ref(), 12.0, 115.0).unwrap();
        d.pointer_button(1, true).unwrap();
        d.pointer_button(1, false).unwrap();
        d.pump(SETTLE);
    };
    click(&mut d);
    assert_eq!(selection(&d, id), (vec![], None), "it was on a row");
    rows.set((0..12).collect());
    d.flush();
    d.pump(SETTLE);
    click(&mut d);
    settings.set_gtk_double_click_time(usual);
    let row = selection(&d, id).1.expect("the second click hit no row");
    assert_eq!(*activated.borrow(), [0u32; 0], "row {row} was clicked once");
}

// ---------------------------------------------------------------------------
// Hosted cells (§2.1)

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

/// Whether `widget` is placed where the table's rows show it.
fn shown_in_rows(widget: &gtk4::Widget, scrolled: &gtk4::ScrolledWindow) -> bool {
    let Some(b) = widget.compute_bounds(scrolled) else {
        return false;
    };
    b.y() + b.height() > 0.0 && b.y() < scrolled.height() as f32
}

/// A hosted field keeps its text, its focus and its preedit (the input
/// method's composition, through GtkIMContext) while its row is out of
/// view and another row has taken the place it had; its widget stays in
/// the window, mapped, outside the rows' clip, never hidden.
fn a_hosted_field_keeps_text_focus_and_preedit_out_of_view() {
    let mut d = boot(notes(200));
    let id = table_of(&d);
    let scrolled = d.table_scrolled(id).unwrap();
    let field = nth(&d, WidgetKind::TextInput, 2);
    d.perform(field, NativeAction::Focus);
    d.perform(field, NativeAction::SetText("kept".into()));
    d.pump(SETTLE);
    let text = |d: &GtkTestDriver| d.snapshot(field).and_then(|s| s.text);
    let widget = d.native_widget(field).unwrap();
    assert!(focused(&d, field), "the field took the focus");
    assert!(
        shown_in_rows(&widget, &scrolled),
        "the field is in its cell"
    );
    // Out of view and back: the text and the focus stay.
    d.scroll_table(id, 150).unwrap();
    assert!(!d.table_rows_in_view(id).unwrap().contains(&2));
    assert_eq!(text(&d).as_deref(), Some("kept"));
    assert!(focused(&d, field), "the focus left the field");
    assert!(
        !shown_in_rows(&widget, &scrolled),
        "the field shows over another row"
    );
    d.scroll_table(id, 0).unwrap();
    assert_eq!(text(&d).as_deref(), Some("kept"));
    assert!(focused(&d, field));
    assert!(shown_in_rows(&widget, &scrolled), "the field is not back");
    // A composition under way survives the same trip.
    d.compose_text(field, "keptかな").unwrap();
    assert_eq!(d.marked_text(field).as_deref(), Some("かな"));
    d.scroll_table(id, 150).unwrap();
    d.pump(SETTLE);
    // Its old place is another row's now (GTK reused the cell); the field
    // is still there, mapped, composing.
    assert!(d.table_rows_in_view(id).unwrap().contains(&152));
    assert!(
        d.widgets().iter().any(|(w, _)| *w == field),
        "the field went"
    );
    assert!(widget.is_mapped(), "a held host is never hidden");
    assert!(!shown_in_rows(&widget, &scrolled));
    assert_eq!(
        d.marked_text(field).as_deref(),
        Some("かな"),
        "the composition ended"
    );
    assert!(focused(&d, field));
    d.scroll_table(id, 0).unwrap();
    d.pump(SETTLE);
    assert_eq!(d.marked_text(field).as_deref(), Some("かな"));
    d.commit_composition(field, "kept仮名").unwrap();
    d.pump(SETTLE);
    assert_eq!(d.marked_text(field), None);
    assert_eq!(text(&d).as_deref(), Some("kept仮名"));
    assert!(focused(&d, field));
}

/// The button that looks like the default one is the one Return presses: in
/// the first row in view.
fn the_default_button_is_in_a_row_in_view() {
    let app = App::new().window(
        Window::new("Default", || {
            Table::new(|| (0..40u32).collect(), |i: &u32| *i)
                .label("table")
                .column(TableColumn::new("a", "A", |i: &u32| {
                    let i = *i;
                    Cell::view(move || Button::new(format!("Go {i}")).role(ButtonRole::Default))
                }))
                .into()
        })
        .size(300.0, 300.0),
    );
    let mut d = GtkTestDriver::new(app).expect("GTK test driver");
    d.pump(Duration::from_millis(400));
    let table = table_of(&d);
    let is_default = |d: &GtkTestDriver, row: u32| {
        let name = format!("Go {row}");
        let mut all = d.widgets().into_iter();
        let button = all.find(|(id, _)| d.snapshot(*id).and_then(|s| s.text) == Some(name.clone()));
        let button = button.and_then(|(id, _)| d.native_widget(id));
        let default = d.window(WindowId(1)).expect("window").default_widget();
        button.is_some() && default == button
    };
    assert!(is_default(&d, 0));
    for row in [2, 9, 1] {
        d.scroll_table(table, row).unwrap();
        d.pump(Duration::from_millis(400));
        assert!(is_default(&d, row), "row {row} is at the top");
    }
}

/// A hosted slider held mid-drag holds its row (`RowHeld`) while the
/// table scrolls it out of view, and lets go when the drag ends; a press
/// that ends holds nothing.
fn a_hosted_slider_mid_drag_holds_its_row() {
    let mut d = boot(
        App::new().window(
            Window::new("Levels", || {
                Table::new(|| (0..2_000u32).collect(), |i: &u32| *i)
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
    let held = |d: &GtkTestDriver| {
        d.events()
            .iter()
            .filter_map(|e| match e {
                Event::RowHeld { held, .. } => Some(*held),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let gone = |d: &GtkTestDriver, slider: WidgetId| !d.widgets().iter().any(|(w, _)| *w == slider);
    let slider = nth(&d, WidgetKind::Slider, 1);
    let widget = d.native_widget(slider).unwrap();
    let (w, h) = (widget.width() as f32, widget.height() as f32);
    // A press that ends holds nothing: the row goes out of view with the
    // others once the focus (which pins a row too) has left the slider.
    d.clear_events();
    d.pointer_move_over(&widget, w * 0.5, h / 2.0).unwrap();
    d.pointer_button(1, true).unwrap();
    d.pointer_button(1, false).unwrap();
    d.pump(SETTLE);
    assert_eq!(held(&d), vec![true, false], "the press reached the slider");
    d.click_table_row(id, 5, Modifiers::NONE).unwrap();
    assert!(focused(&d, id));
    d.scroll_table(id, 1_500).unwrap();
    assert!(
        pump_until(&mut d, Duration::from_secs(5), |d| gone(d, slider)),
        "a press left the row held"
    );
    d.scroll_table(id, 0).unwrap();
    d.pump(SETTLE);
    // A drag under way holds its row out of view: no `RowHeld(false)`
    // until the release, and the slider stays, mapped.
    let slider = nth(&d, WidgetKind::Slider, 1);
    let widget = d.native_widget(slider).unwrap();
    d.clear_events();
    d.pointer_move_over(&widget, w * 0.2, h / 2.0).unwrap();
    d.pointer_button(1, true).unwrap();
    d.pump(Duration::from_millis(50));
    d.pointer_move_over(&widget, w * 0.6, h / 2.0).unwrap();
    d.pump(SETTLE);
    assert_eq!(held(&d), vec![true], "the drag holds its row");
    d.scroll_table(id, 1_500).unwrap();
    d.pump(SETTLE);
    assert!(!d.table_rows_in_view(id).unwrap().contains(&1));
    assert!(!gone(&d, slider), "the dragged slider went");
    assert!(widget.is_mapped(), "a held host is never hidden");
    assert_eq!(held(&d), vec![true], "the row was let go mid-drag");
    // The release lets go; with the focus elsewhere the row goes.
    d.pointer_button(1, false).unwrap();
    d.pump(SETTLE);
    assert_eq!(held(&d), vec![true, false], "the release let go");
    let window = d.window(W).unwrap();
    gtk4::prelude::GtkWindowExt::set_focus(&window, None::<&gtk4::Widget>);
    assert!(
        pump_until(&mut d, Duration::from_secs(5), |d| gone(d, slider)),
        "the row was not let go"
    );
}

/// A slider that goes in the middle of its drag lets go of its row at once,
/// and the drag of the one that is there next holds the row again.
fn a_hosted_slider_that_goes_mid_drag_lets_go_of_its_row() {
    let there = signal(true);
    let mut d = boot(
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
    let held = |d: &GtkTestDriver| {
        d.events()
            .iter()
            .filter_map(|e| match e {
                Event::RowHeld { held, .. } => Some(*held),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    for round in 0..2 {
        let slider = nth(&d, WidgetKind::Slider, 1);
        let widget = d.native_widget(slider).unwrap();
        let (w, h) = (widget.width() as f32, widget.height() as f32);
        d.clear_events();
        d.pointer_move_over(&widget, w * 0.2, h / 2.0).unwrap();
        d.pointer_button(1, true).unwrap();
        d.pump(Duration::from_millis(50));
        d.pointer_move_over(&widget, w * 0.6, h / 2.0).unwrap();
        d.pump(SETTLE);
        assert_eq!(held(&d), [true], "round {round}");
        there.set(false);
        d.flush();
        assert!(!d.widgets().iter().any(|(w, _)| *w == slider));
        assert_eq!(held(&d), [true, false], "round {round}");
        d.pointer_button(1, false).unwrap();
        d.pump(SETTLE);
        assert_eq!(held(&d), [true, false], "round {round}");
        there.set(true);
        d.flush();
        d.pump(SETTLE);
    }
}

// ---------------------------------------------------------------------------
// Accessibility (§3.6)

/// §3.6 on GTK, as Orca reads it: focus the table, End, the driver scrolls
/// to row 5,000, then the row is read over AT-SPI: its name, its position
/// (`posinset`, from 1) and the row count (`setsize`), the attribute names
/// GTK 4 publishes for a row in a list or grid.
fn reaches_row_5000(d: &mut GtkTestDriver, row_role: &str, view_role: &str) {
    let id = table_of(d);
    d.click_table_row(id, 0, Modifiers::NONE).unwrap();
    assert!(focused(d, id), "the table took the focus");
    d.key_press(W, Key::End, Modifiers::NONE);
    d.pump(SETTLE);
    assert_eq!(
        d.table_rows_in_view(id).unwrap().last(),
        Some(&9_999),
        "End reached the last row"
    );
    d.scroll_table(id, 5_000).unwrap();
    d.pump(SETTLE);
    let started = Instant::now();
    let nodes = d
        .table_atspi(id, 4, &|role| role == row_role || role == view_role)
        .unwrap();
    let read = started.elapsed();
    let view = nodes
        .iter()
        .find(|n| n.role == view_role)
        .unwrap_or_else(|| panic!("no {view_role}: {nodes:?}"));
    assert_eq!(view.name, "Machines", "the view's name");
    let row = nodes
        .iter()
        .find(|n| n.role == row_role && n.name == "Machine 5000")
        .unwrap_or_else(|| panic!("no row 5000 among {nodes:?}"));
    println!(
        "table a11y: {view_role} {:?}; row 5000 is a {row_role} named {:?}, attributes {:?} \
         (read in {:.1} ms)",
        view.name,
        row.name,
        row.attributes,
        ms(read)
    );
    assert_eq!(row.attribute("posinset"), Some("5001"), "its position");
    assert_eq!(row.attribute("setsize"), Some("10000"), "the row count");
}

fn atspi_reaches_row_5000_of_a_table() {
    let mut d = boot(machines(10_000, false));
    reaches_row_5000(&mut d, "row", "tree grid");
}

fn atspi_reaches_row_5000_of_a_list() {
    let mut d = boot(list(10_000));
    reaches_row_5000(&mut d, "list item", "list");
}

/// The rows 0 to 199, of which `off` is disabled, in a table of two columns or
/// a list; what is activated goes to `said`.
fn pressable(columns: bool, off: Signal<u32>, said: Signal<Vec<Vec<u32>>>) -> View {
    type Row = (u32, bool);
    let name = |row: &Row| format!("Machine {}", row.0);
    let tells = move |rows: Vec<u32>| said.update(|all| all.push(rows));
    let items = move || (0..200).map(|i| (i, i == off.get())).collect::<Vec<Row>>();
    let rows: View = if columns {
        Table::new(items, |row: &Row| row.0)
            .label("Machines")
            .column(TableColumn::new("name", "Name", move |row: &Row| {
                Cell::text(name(row))
            }))
            .column(TableColumn::new("cpu", "CPU", |row: &Row| {
                Cell::number(format!("{}%", row.0))
            }))
            .disabled(|row: &Row| row.1)
            .selection(signal(None))
            .on_activate(tells)
            .into()
    } else {
        let row = move |row: &Row| ListRow::new(name(row)).disabled(row.1);
        List::new(items, |row: &Row| row.0, row)
            .label("Machines")
            .selection(signal(None))
            .build_rows(BuildRows::Visible)
            .on_activate(tells)
            .into()
    };
    let other = Button::new("Elsewhere");
    Column::new().child(other).child(rows).into()
}

const PRESS: &str = "row.press";

/// The names of what in table `id` can be pressed, over AT-SPI.
fn pressed_by(d: &GtkTestDriver, id: WidgetId) -> Vec<String> {
    let nodes = d.table_atspi(id, 5, &|_| true).unwrap();
    let has = |node: &aluminium_gtk::AtspiNode| node.actions.iter().any(|a| a == PRESS);
    nodes.into_iter().filter(has).map(|n| n.name).collect()
}

/// A screen reader finds the press on the enabled rows, not on a cell or the
/// header, and the row it presses is selected and activated, with the focus on
/// the table. So it is for the rows that come as the table scrolls, in the
/// widgets of those that went.
fn an_atspi_client_presses_a_row() {
    for columns in [true, false] {
        let (off, said) = (signal(2), signal(Vec::new()));
        let content = move || pressable(columns, off, said);
        let window = Window::new("Machines", content).size(420.0, 400.0);
        let mut d = boot(App::new().window(window));
        let id = table_of(&d);
        let role = if columns { "row" } else { "list item" };
        for top in [0, 100] {
            d.scroll_table(id, top).unwrap();
            d.pump(SETTLE);
            d.perform(nth(&d, WidgetKind::Button, 0), NativeAction::Focus);
            d.pump(SETTLE);
            assert!(!focused(&d, id));
            let in_view = d.table_rows_in_view(id).unwrap();
            let named = |i: &u32| format!("Machine {i}");
            let expected = in_view.iter().filter(|i| **i != 2).map(named);
            let found = pressed_by(&d, id);
            for name in expected {
                let times = found.iter().filter(|n| **n == name).count();
                assert_eq!(times, 1, "{columns}: {name} among {found:?}");
            }
            let is_row = |name: &String| name.starts_with("Machine ");
            assert!(found.iter().all(is_row), "{columns}: {found:?}");
            assert!(!found.contains(&named(&2)), "{columns}: {found:?}");
            let row = top + 3;
            let taken = d.table_atspi_perform(id, (role, &named(&row)), PRESS);
            assert_eq!(taken, Ok(true), "{columns}");
            d.pump(SETTLE);
            assert_eq!(said.get_untracked().last(), Some(&vec![row]), "{columns}");
            assert_eq!(selection(&d, id), (vec![range(row, 1)], Some(row)));
            assert!(focused(&d, id), "{columns}: the table has the focus");
        }
        assert_eq!(said.get_untracked().len(), 2, "{columns}");
    }
}

/// The press goes as the table offers it no more or its row is disabled, and
/// comes back.
fn a_press_is_offered_while_it_does_something() {
    use aluminium_core::protocol::{Mutation, Prop};
    use aluminium_core::AccessibilityActions as Actions;
    let (off, said) = (signal(2), signal(Vec::new()));
    let content = move || pressable(true, off, said);
    let mut d = boot(App::new().window(Window::new("Machines", content).size(420.0, 400.0)));
    let id = table_of(&d);
    let offers =
        |d: &GtkTestDriver, row: u32| pressed_by(d, id).contains(&format!("Machine {row}"));
    assert_eq!((offers(&d, 1), offers(&d, 2)), (true, false));
    off.set(1);
    d.flush();
    d.pump(SETTLE);
    assert_eq!((offers(&d, 1), offers(&d, 2)), (false, true));
    for (actions, offered) in [(Actions::NONE, false), (Actions::PRESS, true)] {
        let prop = Prop::AccessibilityActions(actions);
        d.apply_mutations(vec![Mutation::SetProp { id, prop }]);
        d.pump(SETTLE);
        assert_eq!(offers(&d, 2), offered, "{actions:?}");
    }
    assert_eq!(said.get_untracked(), Vec::<Vec<u32>>::new());
}

/// Under an in-window dialog, or an alert of the platform, the rows are not
/// pressed, and they are again once it has gone.
fn a_press_behind_a_dialog_is_refused() {
    use aluminium_core::view::{show_modal_overlay, OverlayHandle, OverlayPlacement};
    use aluminium_core::{show_alert, AlertOptions};
    thread_local! {
        static SHOWN: std::cell::Cell<Option<OverlayHandle>> = const { std::cell::Cell::new(None) };
    }
    for alert in [false, true] {
        let (off, said) = (signal(2), signal(Vec::new()));
        let content = move || {
            let cover = Button::new("Cover").on_click(move || {
                if alert {
                    return show_alert(AlertOptions::new("Sure?"), |_| ());
                }
                let over = || Text::new("Notice").into();
                SHOWN.set(Some(show_modal_overlay(OverlayPlacement::Center, over)));
            });
            let table = pressable(true, off, said);
            Column::new().child(cover).child(table).into()
        };
        let window = Window::new("Machines", content).size(420.0, 400.0);
        let mut d = boot(App::new().window(window));
        let id = table_of(&d);
        d.perform(nth(&d, WidgetKind::Button, 0), NativeAction::Click);
        d.pump(SETTLE);
        let press = |d: &mut GtkTestDriver| {
            let _ = d.table_atspi_perform(id, ("row", "Machine 1"), PRESS);
            d.pump(SETTLE);
        };
        d.clear_events();
        press(&mut d);
        let events = d.events();
        let pressed = |e: &Event| matches!(e, Event::RowPressed { .. });
        assert!(!events.iter().any(pressed), "{alert}: {events:?}");
        assert_eq!(said.get_untracked(), Vec::<Vec<u32>>::new(), "{alert}");
        if alert {
            let asked = d.alerts();
            d.respond_to_alert(asked[0].0, Some(0)).expect("OK");
        } else {
            SHOWN.take().expect("a dialog").close();
        }
        d.flush();
        d.pump(SETTLE);
        press(&mut d);
        assert_eq!(said.get_untracked(), [[1]], "{alert}");
    }
}

// ---------------------------------------------------------------------------
// Size and speed (§3.8)

/// Mount and scroll at 1,000, 100,000 and 1,000,000 rows: each mounts with
/// only the rows in view built, jumps to its middle and turns the wheel a
/// notch at a time, and shows no placeholder on the way. The times are
/// printed for the PR (reported, never gated on): wall time and this
/// thread's CPU time; and how many placeholders GTK bound (rows around the
/// viewport it prepares before the row step has them, never shown).
fn mounts_and_scrolls_at_every_size() {
    for count in [1_000u32, 100_000, 1_000_000] {
        let (wall, cpu) = (Instant::now(), thread_cpu());
        let mut d = GtkTestDriver::new(machines(count, false)).expect("driver");
        let id = table_of(&d);
        assert!(pump_until(&mut d, Duration::from_secs(60), |d| {
            d.table_rows_in_view(id)
                .is_ok_and(|r| r.first() == Some(&0))
                && d.table_rows(id).is_ok_and(|r| !r.is_empty())
                && d.presented(id).is_ok_and(|f| !f.is_empty())
        }));
        let (mount_wall, mount_cpu) = (wall.elapsed(), thread_cpu() - cpu);
        d.pump(SETTLE);
        d.frame_times().unwrap();
        assert_frames_whole(&mut d, id);
        let mount_bound = d.table_bound_misses(id).unwrap();
        let held = d.table_rows(id).unwrap().len();
        assert!(held < 200, "{held} rows held of {count}");
        let (wall, cpu) = (Instant::now(), thread_cpu());
        d.scroll_table(id, count / 2).expect("jump");
        let (jump_wall, jump_cpu) = (wall.elapsed(), thread_cpu() - cpu);
        assert_eq!(
            d.table_rows_in_view(id).unwrap().first(),
            Some(&(count / 2))
        );
        d.pump(SETTLE);
        assert_frames_whole(&mut d, id);
        let jump = renders(d.frame_times().unwrap());
        // Then a notch at a time, as the wheel turns: real XTEST notches.
        d.clear_events();
        let first = d.table_rows_in_view(id).unwrap()[0];
        let cpu = thread_cpu();
        for _ in 0..30 {
            assert!(d.wheel_table(id, 1).unwrap(), "no XTEST");
            d.pump(Duration::from_millis(20));
        }
        d.pump(SETTLE);
        let notches_cpu = thread_cpu() - cpu;
        let last = d.table_rows_in_view(id).unwrap()[0];
        assert!(last > first, "the wheel did not scroll: {first} → {last}");
        assert!(
            !visible_reports(&mut d, id).is_empty(),
            "the core heard no scroll"
        );
        let frames = assert_frames_whole(&mut d, id);
        let notches = renders(d.frame_times().unwrap());
        let bound = d.table_bound_misses(id).unwrap();
        println!(
            "table timing: {count} rows: mount {:.1} ms wall, {:.1} ms CPU \
             ({mount_bound} placeholders bound); jump to row {} {:.1} ms wall, \
             {:.1} ms CPU ({} frames, render max {:.2} ms); 30 wheel notches \
             (rows {first} → {last}): {:.1} ms CPU, {frames} frames, render median \
             {:.2} ms, max {:.2} ms; {bound} placeholders bound in all, {} shown",
            ms(mount_wall),
            ms(mount_cpu),
            count / 2,
            ms(jump_wall),
            ms(jump_cpu),
            jump.len(),
            ms(jump.last().copied().unwrap_or_default()),
            ms(notches_cpu),
            ms(notches.get(notches.len() / 2).copied().unwrap_or_default()),
            ms(notches.last().copied().unwrap_or_default()),
            d.table_misses(id).unwrap(),
        );
        assert!(frames >= 10, "only {frames} frames for 30 notches");
        assert_eq!(d.table_misses(id).unwrap(), 0, "a placeholder in view");
        assert!(
            jump_wall < Duration::from_secs(10),
            "the jump to the middle took {jump_wall:?}"
        );
    }
}

/// A fling through 100,000 rows, 1,250 rows a step: every frame painted on
/// the way holds its rows, each the right one. GTK's placeholders (rows it
/// binds around the viewport before the row step has them) are counted and
/// printed: none is ever shown.
fn a_fling_through_100_000_rows_draws_no_placeholder_and_no_wrong_row() {
    let mut d = boot(machines(100_000, false));
    let id = table_of(&d);
    d.presented(id).unwrap();
    let mounted = d.table_bound_misses(id).unwrap();
    let mut frames = 0;
    let mut top = 0;
    while top < 99_000 {
        top += 1_250;
        d.scroll_table(id, top).expect("scroll");
        frames += assert_frames_whole(&mut d, id);
    }
    let bound = d.table_bound_misses(id).unwrap();
    println!(
        "table fling: 100,000 rows, {frames} frames, placeholders bound by GTK: \
         {mounted} at mount, {} over the fling; shown: {}",
        bound - mounted,
        d.table_misses(id).unwrap()
    );
    assert!(frames > 10, "only {frames} frames drawn");
    assert_eq!(d.table_misses(id).unwrap(), 0, "a placeholder in view");
}

// ---------------------------------------------------------------------------
// Scrolling from every path reaches the core

/// 300 rows, the table focused.
fn three_hundred() -> (GtkTestDriver, WidgetId) {
    let mut d = boot(machines(300, false));
    let id = table_of(&d);
    d.clear_events();
    (d, id)
}

/// The table scrolled away from the top, the core heard it (a
/// `RowsVisible` from there), and the rows in view are the rows the core
/// holds there, drawn whole.
fn assert_scrolled(d: &mut GtkTestDriver, id: WidgetId, how: &str) -> u32 {
    d.pump(SETTLE);
    let top = d.table_rows_in_view(id).unwrap()[0];
    assert!(top > 0, "{how}: still at the top");
    let heard = visible_reports(d, id);
    assert!(
        heard.iter().any(|&first| first > 0),
        "{how}: the core heard no scroll ({heard:?})"
    );
    let rows = d.table_rows(id).unwrap();
    assert!(
        rows.iter().any(|r| r.index == top),
        "{how}: row {top} in view is not held"
    );
    assert_frames_whole(d, id);
    top
}

fn the_wheel_reaches_the_core() {
    let (mut d, id) = three_hundred();
    let adj = d.table_scrolled(id).unwrap().vadjustment();
    assert!(d.wheel_table(id, 5).unwrap(), "no XTEST");
    assert!(
        adj.value() > 0.0 || {
            d.pump(SETTLE);
            adj.value() > 0.0
        }
    );
    let top = assert_scrolled(&mut d, id, "wheel down");
    assert!(d.wheel_table(id, -2).unwrap());
    d.pump(SETTLE);
    let up = d.table_rows_in_view(id).unwrap()[0];
    assert!(up < top, "the wheel up moved up: {top} then {up}");
}

/// A touchpad's swipe ends with GTK's kinetic deceleration, which moves
/// the adjustment on the frame clock after the fingers have left: the core
/// hears those moves too.
fn a_kinetic_touchpad_scroll_reaches_the_core_as_it_decelerates() {
    let (mut d, id) = three_hundred();
    let scrolled = d.table_scrolled(id).unwrap();
    assert!(scrolled.is_kinetic_scrolling(), "kinetic scrolling is on");
    let kinetic = |phase: gtk4::PropagationPhase| {
        scrolled
            .observe_controllers()
            .into_iter()
            .filter_map(|c| c.ok())
            .filter_map(|c| c.downcast::<gtk4::EventControllerScroll>().ok())
            .find(|c| {
                c.flags()
                    .contains(gtk4::EventControllerScrollFlags::KINETIC)
                    && c.propagation_phase() == phase
            })
            .expect("the scrolled window's kinetic scroll controllers")
    };
    let scroll = kinetic(gtk4::PropagationPhase::Bubble);
    let capture = kinetic(gtk4::PropagationPhase::Capture);
    let adj = scrolled.vadjustment();
    let before = adj.value();
    scroll.emit_by_name::<()>("scroll-begin", &[]);
    for _ in 0..3 {
        let _: bool = scroll.emit_by_name("scroll", &[&0.0f64, &3.0f64]);
        d.pump(Duration::from_millis(16));
    }
    let after_swipe = adj.value();
    capture.emit_by_name::<()>("decelerate", &[&0.0f64, &1500.0f64]);
    scroll.emit_by_name::<()>("scroll-end", &[]);
    let mut values = vec![adj.value()];
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(2000) {
        d.pump(Duration::from_millis(50));
        values.push(adj.value());
    }
    let after = adj.value();
    let moves = values.windows(2).filter(|p| p[1] > p[0] + 0.01).count();
    println!(
        "table kinetic: adjustment {before} → {after_swipe} (swipe) → {after} \
         (deceleration, {moves} frames of motion)"
    );
    assert!(after_swipe > before, "the swipe scrolled");
    assert!(after > after_swipe + 1.0, "the deceleration scrolled on");
    assert!(moves >= 2, "the deceleration ran over frames: {values:?}");
    assert_scrolled(&mut d, id, "kinetic");
}

/// The scroll bar dragged with the real pointer: the core hears it.
fn dragging_the_scroll_bar_reaches_the_core() {
    let (mut d, id) = three_hundred();
    let scrolled = d.table_scrolled(id).unwrap();
    let bar = scrolled.vscrollbar();
    let adj = scrolled.vadjustment();
    // Hover first: an overlay bar grows under the pointer.
    let (bw, bh) = (bar.width() as f32, bar.height() as f32);
    let x = bw / 2.0;
    d.pointer_move_over(&bar, x, 8.0).unwrap();
    d.pump(Duration::from_millis(200));
    let before = adj.value();
    d.pointer_move_over(&bar, bar.width() as f32 / 2.0, 6.0)
        .unwrap();
    d.pointer_button(1, true).unwrap();
    d.pump(Duration::from_millis(50));
    for step in 1..=5 {
        d.pointer_move_over(&bar, x, 6.0 + step as f32 * bh / 12.0)
            .unwrap();
        d.pump(Duration::from_millis(30));
    }
    d.pointer_button(1, false).unwrap();
    d.pump(SETTLE);
    let after = adj.value();
    println!("table scroll bar drag: adjustment {before} → {after}");
    assert!(after > before + 1.0, "the drag moved the adjustment");
    assert_scrolled(&mut d, id, "scroll bar drag");
}

/// An assistive client sets the scroll bar's value over AT-SPI: the core
/// hears the scroll.
fn an_atspi_client_scrolling_the_bar_reaches_the_core() {
    let (mut d, id) = three_hundred();
    let adj = d.table_scrolled(id).unwrap().vadjustment();
    let half = (adj.upper() - adj.page_size()) / 2.0;
    d.cells_atspi_scroll(id, half).unwrap();
    assert!(
        (adj.value() - half).abs() < 1.0,
        "the client moved the adjustment: {}",
        adj.value()
    );
    let top = assert_scrolled(&mut d, id, "AT-SPI");
    assert!((100..200).contains(&top), "half way: {top}");
}

/// `gtk-overlay-scrolling` is every test's: put back, also after a failure.
struct OverlayScrolling(gtk4::Settings, bool);

impl OverlayScrolling {
    fn hold() -> Self {
        let settings = gtk4::Settings::default().expect("GTK settings");
        let was = settings.is_gtk_overlay_scrolling();
        OverlayScrolling(settings, was)
    }

    fn set(&self, on: bool) {
        self.0.set_gtk_overlay_scrolling(on);
    }
}

impl Drop for OverlayScrolling {
    fn drop(&mut self) {
        self.set(self.1);
    }
}

/// With overlay scrolling off (`gtk-overlay-scrolling`, the user's setting:
/// classic scroll bars that take width), the table still scrolls, selects
/// and draws whole rows; the last column ends inside the rows' area.
fn scrolls_and_selects_with_overlay_scrolling_off() {
    let setting = OverlayScrolling::hold();
    setting.set(false);
    let (mut d, id) = three_hundred();
    let scrolled = d.table_scrolled(id).unwrap();
    d.pump(SETTLE);
    assert!(
        !scrolled.vscrollbar().has_css_class("overlay-indicator"),
        "the scroll bar stands beside the rows"
    );
    assert!(d.wheel_table(id, 4).unwrap());
    let top = assert_scrolled(&mut d, id, "wheel, overlay scrolling off");
    d.click_table_row(id, top + 1, Modifiers::NONE).unwrap();
    assert_eq!(selection(&d, id), (vec![range(top + 1, 1)], Some(top + 1)));
    d.scroll_table(id, 200).unwrap();
    assert_eq!(d.table_rows_in_view(id).unwrap()[0], 200);
    assert_frames_whole(&mut d, id);
    let columns = d.table_text_columns(id).unwrap();
    let bar = scrolled.vscrollbar();
    let rows_right = scrolled.width() as f32 - bar.width() as f32;
    // The columns fill the rows' area to the scroll bar and no further.
    let across = scrolled.hadjustment();
    assert!(
        (across.upper() - across.page_size()).abs() < 1.0,
        "the columns are {} wide in {}",
        across.upper(),
        across.page_size()
    );
    for column in &columns {
        for (_, _, end) in &column.cells {
            assert!(
                *end <= rows_right + 0.5,
                "column {} text ends at {end}, under the scroll bar at {rows_right}",
                column.column
            );
        }
    }
}

/// The user's scroll bar setting changes while the table is open: the
/// columns make room for the bar, and take the room back, and end where the
/// rows' area does, also where each is a fraction of a pixel. So does a table
/// of an ops client, whose first batch comes before the core starts.
fn an_open_table_follows_the_scroll_bar_setting() {
    let setting = OverlayScrolling::hold();
    setting.set(true);
    let app = boot(
        App::new().window(
            Window::new("Machines", || {
                let column = |id: &str| {
                    TableColumn::new(id, id, |i: &u32| Cell::text(format!("Machine {i}"))).width(
                        TableColumnWidth::Flexible {
                            min: None,
                            ideal: Some(Length::Points(150.1)),
                            max: None,
                        },
                    )
                };
                Table::new(|| (0..300u32).collect(), |i: &u32| *i)
                    .label("Machines")
                    .column(column("a"))
                    .column(column("b"))
                    .column(column("c"))
                    .column(column("d"))
                    .into()
            })
            .size(602.0, 400.0),
        ),
    );
    follows_the_scroll_bar_setting("rust", app, &setting);
    setting.set(true);
    let core = UiCore::new(App::new());
    core.apply_ops(&a_client_table()).expect("the ops");
    let mut client = GtkTestDriver::from_core(core).expect("GTK driver");
    client.pump(SETTLE);
    follows_the_scroll_bar_setting("client", client, &setting);
}

/// [`an_open_table_follows_the_scroll_bar_setting`], for the table of `d`.
fn follows_the_scroll_bar_setting(whose: &str, mut d: GtkTestDriver, setting: &OverlayScrolling) {
    let id = table_of(&d);
    let scrolled = d.table_scrolled(id).unwrap();
    let mut check = |bar: bool| {
        d.pump(SETTLE);
        let across = scrolled.hadjustment();
        let taken = match bar {
            true => scrolled.vscrollbar().width(),
            false => 0,
        };
        println!(
            "{whose}, bar {bar} ({taken} wide): columns {} in {} of {}",
            across.upper(),
            across.page_size(),
            scrolled.width()
        );
        assert_eq!(bar, taken > 0, "{whose}: a bar beside the rows");
        assert!(
            across.upper() <= across.page_size(),
            "{whose}, bar {bar}: nothing scrolls sideways"
        );
        let mut columns = 0;
        let view = d.table_view(id).unwrap();
        let view = view.downcast::<gtk4::ColumnView>().expect("a column view");
        for column in view.columns().iter::<gtk4::ColumnViewColumn>() {
            columns += column.unwrap().fixed_width();
        }
        // The bar's own border is not in its width.
        let room = across.page_size();
        assert!(
            (f64::from(scrolled.width() - taken) - room).abs() <= 2.0,
            "{whose}, bar {bar}: {room} left beside {taken}"
        );
        assert_eq!(
            f64::from(columns),
            room,
            "{whose}, bar {bar}: the columns end at the edge"
        );
    };
    check(false);
    setting.set(false);
    check(true);
    setting.set(true);
    check(false);
    // A change that comes as the window goes does not hold up its end.
    setting.set(false);
    drop(d);
}

/// A window of 602 points filled by a table of four columns and 300 rows.
fn a_client_table() -> Vec<Op> {
    let text = |t: &str| Value::Text(t.into());
    let id = NodeId(1);
    let column =
        |key: &str| Value::Record(vec![("key".into(), text(key)), ("title".into(), text(key))]);
    let row = |i: u32| {
        let cells = Value::List(vec![text(&format!("Machine {i}")); 4]);
        Value::Record(vec![
            ("key".into(), text(&i.to_string())),
            ("cells".into(), cells),
        ])
    };
    let prop = |name: &str, value| Op::SetCompositeProp {
        id,
        name: name.into(),
        value,
    };
    vec![
        Op::CreateNode {
            id,
            kind: NodeKind::Composite(CompositeKind::named("Table")),
        },
        prop(
            "columns",
            Value::List(["a", "b", "c", "d"].map(column).into()),
        ),
        prop("items", Value::List((0..300).map(row).collect())),
        Op::OpenWindow {
            window: W,
            options: WindowOptions::new("Machines").size(602.0, 400.0),
            root: id,
        },
    ]
}

/// Rows measured while a column was narrow, and gone since, do not keep
/// their heights when it is wide; the topmost row stays where it is on
/// screen (W6-BF).
fn a_resize_forgets_heights_and_keeps_the_topmost_row() {
    let mut d = boot(
        App::new().window(
            Window::new("Notes", || {
                Table::new(|| (0..300u32).collect(), |i: &u32| *i)
                    .label("Notes")
                    .column(TableColumn::new("note", "Note", |i: &u32| {
                        let text = format!("Machine {i} has a note. {}", "Many words. ".repeat(12));
                        Cell::view(move || Text::new(text.clone()).wrap())
                    }))
                    .into()
            })
            .size(200.0, 400.0),
        ),
    );
    let id = table_of(&d);
    d.scroll_table(id, 150).unwrap();
    d.pump(SETTLE);
    // Partly scrolled past.
    let down = d.table_scrolled(id).unwrap().vadjustment();
    down.set_value(down.value() + 7.0);
    d.pump(SETTLE);
    let first = |d: &mut GtkTestDriver| {
        let frames = d.presented(id).unwrap();
        let row = &frames.last().expect("a frame").rows[0];
        (row.index, row.y, row.height)
    };
    let extent = |d: &GtkTestDriver| d.table_scrolled(id).unwrap().vadjustment().upper();
    let (index, y, tall) = first(&mut d);
    let before = extent(&d);
    d.resize_window(W, 1_400.0, 400.0).unwrap();
    d.pump(SETTLE);
    let (index_after, y_after, low) = first(&mut d);
    println!("row {index} at {y}, {tall} tall; then {index_after} at {y_after}, {low} tall");
    println!("extent {before}, then {}", extent(&d));
    println!("view {} wide", d.table_view(id).unwrap().width());
    assert!(y < 0.0, "the topmost row is cut");
    assert_eq!(index_after, index);
    assert!((y_after - y).abs() <= 1.0, "moved from {y} to {y_after}");
    assert!(low < tall, "the text wrapped before only");
    // The header is not in it.
    assert!(
        extent(&d) <= 300.0 * f64::from(low) + 1.0,
        "{} for 300 rows of {low}: heights of the old width",
        extent(&d)
    );
}

// ---------------------------------------------------------------------------
// Geometry

/// Each column's cell text lines up with its header title: a leading
/// column's text starts where the title starts, a trailing (number)
/// column's ends where the title ends; in libadwaita's style and in a
/// design kit's drawn look.
fn cell_text_lines_up_under_the_header_titles() {
    for kit in [false, true] {
        let app = App::new().window(
            Window::new("Machines", move || {
                let table = || {
                    Table::new(|| (0..50u32).collect(), |i: &u32| *i)
                        .label("Machines")
                        .column(TableColumn::new("name", "Name", |i: &u32| {
                            Cell::text(format!("Machine {i}"))
                        }))
                        .column(TableColumn::new("cpu", "CPU", |i: &u32| {
                            Cell::number(format!("{}%", i % 100))
                        }))
                        .into()
                };
                if kit {
                    aluminium_core::theme::ThemeScope::new_with(
                        aluminium_core::theme::DesignKit::aluminium().build(),
                        table,
                    )
                    .into()
                } else {
                    table()
                }
            })
            .size(420.0, 400.0),
        );
        let d = boot(app);
        let id = table_of(&d);
        let columns = d.table_text_columns(id).unwrap();
        assert_eq!(columns.len(), 2);
        for (column, end) in [(&columns[0], false), (&columns[1], true)] {
            let (start, stop) = column.header.expect("a header title");
            assert!(
                !column.cells.is_empty(),
                "no cells in column {}",
                column.column
            );
            for &(row, a, b) in &column.cells {
                let (text, title) = if end { (b, stop) } else { (a, start) };
                assert!(
                    (text - title).abs() <= 1.0,
                    "kit {kit}, column {}, row {row}: text {} at {text}, title at {title}",
                    column.column,
                    if end { "ends" } else { "starts" }
                );
            }
        }
    }
}

/// The header is as tall as the core counts it (`theme::table_header_height`,
/// ruling A).
fn the_header_is_as_tall_as_the_theme_says() {
    let d = boot(machines(200, false));
    let id = table_of(&d);
    let theme = d.core().theme_at(ThemePlace::Widget(id)).expect("a theme");
    let body = theme.type_style(TextRole::Body);
    let expected = aluminium_core::theme::table_header_height(theme.theme(), &body);
    let view = d.table_view(id).unwrap();
    let header = view.first_child().expect("a header");
    assert_eq!(header.css_name(), "header");
    assert_eq!(header.height() as f32, expected.round());
}

/// A drawn look's header titles have the look's colour, which its button
/// has too: libadwaita's own 40 % of that would leave a kit's titles at
/// 1.93:1.
fn a_kits_header_titles_have_the_colour_it_gives() {
    fn labels(widget: &gtk4::Widget, found: &mut Vec<gtk4::Widget>) {
        let mut child = widget.first_child();
        while let Some(c) = child {
            if c.css_name() == "label" {
                found.push(c.clone());
            }
            labels(&c, found);
            child = c.next_sibling();
        }
    }
    let d = boot(
        App::new().window(
            Window::new("Machines", || {
                aluminium_core::theme::ThemeScope::new_with(
                    aluminium_core::theme::DesignKit::aluminium().build(),
                    || -> View {
                        Table::new(|| (0..50u32).collect(), |i: &u32| *i)
                            .label("Machines")
                            .column(TableColumn::new("name", "Name", |i: &u32| {
                                Cell::text(format!("Machine {i}"))
                            }))
                            .column(TableColumn::new("cpu", "CPU", |i: &u32| {
                                Cell::number(format!("{}%", i % 100))
                            }))
                            .into()
                    },
                )
                .into()
            })
            .size(420.0, 400.0),
        ),
    );
    let header = d.table_view(table_of(&d)).unwrap().first_child();
    let header = header.expect("a header");
    let mut button = header.first_child();
    let mut titles = 0;
    while let Some(b) = button {
        let mut found = Vec::new();
        labels(&b, &mut found);
        for label in found {
            assert_eq!(label.color(), b.color(), "a title's colour");
            titles += 1;
        }
        button = b.next_sibling();
    }
    assert!(titles >= 2, "{titles} titles");
}

/// GTK's rows are exactly as tall as the core measured them (libadwaita's
/// row padding, minimum height and separator border take nothing): the
/// rows GTK laid out are where the model has them, so a jump far down
/// lands on the row the core put there.
fn rows_are_as_tall_as_the_core_measured_them() {
    for app in [machines(10_000, false), list(10_000)] {
        let mut d = boot(app);
        let id = table_of(&d);
        let check = |d: &mut GtkTestDriver,
                     frames: Vec<aluminium_core::inspect::PresentedFrame>| {
            let heights: std::collections::HashMap<u32, f32> = d
                .table_rows(id)
                .unwrap()
                .into_iter()
                .map(|r| (r.index, r.height))
                .collect();
            let frame = frames.last().expect("a frame");
            let mut checked = 0;
            for row in &frame.rows {
                if let Some(h) = heights.get(&row.index) {
                    assert_eq!(
                        row.height, *h,
                        "row {} drawn {} tall, measured {h}",
                        row.index, row.height
                    );
                    checked += 1;
                }
            }
            assert!(checked > 5, "only {checked} rows compared");
        };
        let frames = d.presented(id).unwrap();
        check(&mut d, frames);
        // Far down: the row at the top is the one the model has there, and
        // the rows GTK laid out there are as tall as the core measured.
        d.scroll_table(id, 7_777).unwrap();
        d.pump(SETTLE);
        assert_eq!(d.table_rows_in_view(id).unwrap()[0], 7_777);
        let frames = d.presented(id).unwrap();
        assert_eq!(frames.last().unwrap().rows[0].index, 7_777);
        check(&mut d, frames);
    }
}

// ---------------------------------------------------------------------------
// Context menu, disabled table, list width

/// A right click on a row asks for the row's menu (`RowMenuRequested`):
/// the core opens the menu the app gave the table, with the row; choosing
/// from it runs the item, and the focus comes back to the table (GTK gives
/// it to the window's first focusable widget as a popover closes).
fn a_context_click_asks_for_the_rows_menu_and_the_focus_comes_back() {
    let opened = signal(None::<u32>);
    let mut d = boot(
        App::new().window(
            Window::new("Machines", move || {
                aluminium_core::Column::new()
                    .child(TextInput::new().placeholder("first"))
                    .child(
                        Table::new(|| (0..50u32).collect(), |i: &u32| *i)
                            .label("Machines")
                            .column(TableColumn::new("name", "Name", |i: &u32| {
                                Cell::text(format!("Machine {i}"))
                            }))
                            .selection(signal(None::<u32>))
                            .context_menu(move |rows: Vec<u32>| {
                                let row = rows.first().copied();
                                Menu::new("Row")
                                    .item(MenuItem::new("Open", move || opened.set(row)))
                            }),
                    )
                    .into()
            })
            .size(420.0, 400.0),
        ),
    );
    let id = table_of(&d);
    d.click_table_row(id, 1, Modifiers::NONE).unwrap();
    assert!(focused(&d, id));
    d.click_table_row_with(id, 4, Modifiers::NONE, 3, 1)
        .unwrap();
    assert!(
        pump_until(&mut d, Duration::from_secs(3), |d| d
            .context_menu()
            .is_some()),
        "the right click opened no menu"
    );
    d.choose_context_menu_item(&["Open"]).unwrap();
    assert!(pump_until(&mut d, Duration::from_secs(3), |_| opened
        .get()
        .is_some()));
    assert_eq!(opened.get(), Some(4));
    d.pump(SETTLE);
    assert!(d.context_menu().is_none(), "the menu closed");
    assert!(
        focused(&d, id),
        "the focus is not back on the table but on {:?}",
        d.focused()
    );
    // Dismissed without a choice too.
    d.click_table_row_with(id, 6, Modifiers::NONE, 3, 1)
        .unwrap();
    assert!(pump_until(&mut d, Duration::from_secs(3), |d| d
        .context_menu()
        .is_some()));
    d.key_press(W, Key::Escape, Modifiers::NONE);
    d.pump(SETTLE);
    assert!(d.context_menu().is_none());
    assert!(
        focused(&d, id),
        "Escape left the focus on {:?}",
        d.focused()
    );
}

/// `Prop::Enabled(false)` disables the table: a click selects nothing, a
/// key moves nothing, and its snapshot reads disabled.
fn a_disabled_table_takes_no_click_and_no_key() {
    use aluminium_core::protocol::{Mutation, Prop};
    let mut d = boot(machines(20, false));
    let id = table_of(&d);
    d.click_table_row(id, 4, Modifiers::NONE).unwrap();
    assert_eq!(d.table_selection(id).unwrap().lead, Some(4));
    d.apply_mutations(vec![Mutation::SetProp {
        id,
        prop: Prop::Enabled(false),
    }]);
    d.pump(SETTLE);
    assert!(!d.snapshot(id).unwrap().enabled, "the table reads enabled");
    d.click_table_row(id, 7, Modifiers::NONE).unwrap();
    d.key_press(W, Key::ArrowDown, Modifiers::NONE);
    d.pump(SETTLE);
    assert_eq!(selection(&d, id), (vec![range(4, 1)], Some(4)));
}

/// A list's one column spans the list, however wide its window is.
fn a_lists_one_column_spans_the_list() {
    let mut d = boot(list(50));
    let id = table_of(&d);
    let spans = |d: &GtkTestDriver| {
        let view = d.table_view(id).unwrap();
        let columns = d.table_text_columns(id).unwrap();
        let row = view.first_child().expect("a row");
        (row.width(), view.width(), columns[0].cells.len())
    };
    let (row, width, cells) = spans(&d);
    assert!(cells > 0);
    assert_eq!(row, width, "a row of {row} in a list {width} wide");
    let window = d.window(W).unwrap();
    window.set_default_size(640, 400);
    d.resize_window(W, 640.0, 400.0).unwrap();
    d.pump(SETTLE);
    let (row, width, _) = spans(&d);
    assert!(width > 600, "the list did not widen: {width}");
    assert_eq!(row, width, "a row of {row} in a list {width} wide");
}

/// The gallery's Tables page switched into a design kit at run time (the
/// `tables-kit` scene): the tables are mounted again under the kit's theme,
/// with their `TableLook`, and the window settles and paints, with the
/// processes table's rows and the empty table's placeholder.
fn tables_switched_into_a_kit_settle_and_paint() {
    use aluminium_core::components::content::EmptyState;
    use aluminium_core::components::content::TableColumnWidth;
    use aluminium_core::theme::{DesignKit, Length, ThemeScope};
    let design = signal(0usize);
    let samples = move || -> View {
        let number = |id: &'static str, title: &'static str| {
            TableColumn::new(id, title, |i: &u32| {
                Cell::number(format!("{}", i * 7 % 1000))
            })
            .width(TableColumnWidth::Fixed(Length::Points(88.0)))
            .sort_by(|a: &u32, b: &u32| a.cmp(b))
        };
        let processes = Table::new(|| (0..10_000u32).collect(), |i: &u32| *i)
            .label("Processes")
            .column(
                TableColumn::new("name", "Name", |i: &u32| Cell::text(format!("Machine {i}")))
                    .sort_by(|a: &u32, b: &u32| a.cmp(b)),
            )
            .column(number("pid", "PID"))
            .column(number("cpu", "% CPU"))
            .column(number("memory", "Memory"))
            .multi_selection(signal(vec![3u32, 5]));
        let empty = Table::new(Vec::<u32>::new, |i: &u32| *i)
            .label("Downloads")
            .column(TableColumn::new("name", "Name", |i: &u32| {
                Cell::text(format!("{i}"))
            }))
            .column(TableColumn::new("size", "Size", |i: &u32| {
                Cell::number(format!("{i}"))
            }))
            .empty(|| EmptyState::new("No Downloads").message("Files you download appear here."));
        aluminium_core::VStack::new()
            .child(
                aluminium_core::Column::new()
                    .height(280.0)
                    .min_height(280.0)
                    .child(processes),
            )
            .child(
                aluminium_core::Column::new()
                    .height(160.0)
                    .min_height(160.0)
                    .child(empty),
            )
            .into()
    };
    let mut d = boot(
        App::new().window(
            Window::new("Tables", move || {
                Dyn::new(move || match design.get() {
                    0 => samples(),
                    _ => ThemeScope::new_with(DesignKit::aluminium().build(), samples).into(),
                })
                .into()
            })
            .size(700.0, 600.0),
        ),
    );
    let id = table_of(&d);
    assert!(
        !d.presented(id).unwrap().is_empty(),
        "the platform's tables painted"
    );
    // Over the table, the pointer has GTK fade its scroll bar in and out
    // again: frames that come to an end.
    d.pointer_move(id, 100.0, 100.0).unwrap();
    design.set(1);
    d.flush();
    d.pump(SETTLE);
    let id = table_of(&d);
    let painted = pump_until(&mut d, Duration::from_secs(5), |d| {
        d.presented(id).is_ok_and(|f| !f.is_empty())
    });
    let clock = d.window(W).unwrap().frame_clock().expect("a frame clock");
    let mut counts = Vec::new();
    let rests = pump_until(&mut d, Duration::from_secs(5), |d| {
        let (before, start) = (clock.frame_counter(), Instant::now());
        while start.elapsed() < Duration::from_millis(500) {
            d.pump(Duration::from_millis(20));
        }
        counts.push(clock.frame_counter() - before);
        counts.last() < Some(&10)
    });
    println!("table kit: painted {painted}, frames in each 0.5 s: {counts:?}");
    assert!(painted, "the kit's table never painted");
    assert_frames_whole(&mut d, id);
    assert!(rests, "the window keeps laying out: {counts:?} frames");
    // Inside the kit's border the rows start where the model has them.
    let adj = d.table_scrolled(id).unwrap().vadjustment();
    assert_eq!(adj.value(), 0.0, "GTK scrolled off the top");
    assert_eq!(d.table_rows_in_view(id).unwrap()[0], 0);
    d.scroll_table(id, 4_000).unwrap();
    assert_eq!(d.table_rows_in_view(id).unwrap()[0], 4_000);
    assert_frames_whole(&mut d, id);
}

/// A flexible column shares the width the fixed ones leave, so the rows
/// (their separators, hover and selection) span the table; a fixed column
/// keeps its width.
fn flexible_columns_share_the_width_left_and_rows_span_the_table() {
    use aluminium_core::components::content::TableColumnWidth;
    use aluminium_core::theme::Length;
    let d = boot(
        App::new().window(
            Window::new("Machines", || {
                Table::new(|| (0..50u32).collect(), |i: &u32| *i)
                    .label("Machines")
                    .column(TableColumn::new("name", "Name", |i: &u32| {
                        Cell::text(format!("Machine {i}"))
                    }))
                    .column(
                        TableColumn::new("cpu", "CPU", |i: &u32| Cell::number(format!("{i}")))
                            .width(TableColumnWidth::Fixed(Length::Points(88.0))),
                    )
                    .into()
            })
            .size(600.0, 400.0),
        ),
    );
    let id = table_of(&d);
    let view = d.table_view(id).unwrap();
    let header = view.first_child().expect("a header");
    let buttons: Vec<gtk4::Widget> =
        std::iter::successors(header.first_child(), |w| w.next_sibling()).collect();
    assert_eq!(buttons.len(), 2, "two column headers");
    // Each header button sits inside its column by the same margin: the
    // columns' edges are the buttons' left edges less the first's.
    let xs: Vec<f32> = buttons
        .iter()
        .map(|b| b.compute_bounds(&view).expect("bounds").x())
        .collect();
    let margin = xs[0];
    let widths = [xs[1] - xs[0], view.width() as f32 - (xs[1] - margin)];
    println!("table columns: {widths:?} in a view {} wide", view.width());
    assert!(
        (widths[1] - 88.0).abs() <= 1.0,
        "the fixed column keeps its width"
    );
    assert!(
        widths[0] > 400.0,
        "the flexible column did not take the width left: {widths:?}"
    );
    let frames = d.table_text_columns(id).unwrap();
    assert!(!frames[0].cells.is_empty());
}

/// What the `lists-pair` comparison found, as positions: a native list's
/// rows draw as the composed list's do. Each list is mounted alone in the
/// same window; then, in the window's coordinates, the title's text starts
/// at the same x (the composed label pads its text inside its frame), the
/// accessory (a hosted "12") sits at the row's trailing edge, centred on
/// the row, at the same place, and a disabled row's icon has the composed
/// row's disabled tint.
fn a_native_lists_rows_sit_as_the_composed_lists() {
    #[derive(Debug)]
    struct Seen {
        title: f32,
        accessory: (f32, f32, f32, f32),
        disabled_tint: [f32; 4],
    }
    fn widgets(w: &gtk4::Widget, out: &mut Vec<gtk4::Widget>) {
        out.push(w.clone());
        let mut c = w.first_child();
        while let Some(ch) = c {
            widgets(&ch, out);
            c = ch.next_sibling();
        }
    }
    let seen = |build: BuildRows| -> Seen {
        let d = boot(
            App::new().window(
                Window::new("Mail", move || {
                    List::new(
                        || vec![0u32, 1, 2],
                        |i: &u32| *i,
                        |i: &u32| match i {
                            0 => ListRow::new("Inbox").icon("mail").detail("12"),
                            1 => ListRow::new("Sent").icon("mail"),
                            _ => ListRow::new("Archive").icon("folder").disabled(true),
                        },
                    )
                    .label("Mailboxes")
                    .build_rows(build)
                    .into()
                })
                .size(420.0, 300.0),
            ),
        );
        let window = d.window(W).unwrap();
        let root: gtk4::Widget = window.upcast();
        let mut all = Vec::new();
        widgets(&root, &mut all);
        let label = |text: &str| {
            all.iter()
                .filter(|w| w.is_mapped())
                .find(|w| {
                    w.downcast_ref::<gtk4::Label>()
                        .is_some_and(|l| l.text() == text)
                })
                .cloned()
                .unwrap_or_else(|| panic!("no label {text:?}"))
        };
        let bounds = |w: &gtk4::Widget| w.compute_bounds(&root).expect("bounds");
        // The text's start: the frame, plus the padding a composed label
        // keeps inside it (`alu-label`).
        let title = label("Inbox");
        let pad = if title.has_css_class("alu-label") {
            2.0
        } else {
            0.0
        };
        let accessory = bounds(&label("12"));
        // The disabled row's icon: the picture beside "Archive".
        let archive = bounds(&label("Archive"));
        let icon = all
            .iter()
            .filter(|w| w.is_mapped() && w.downcast_ref::<gtk4::Picture>().is_some())
            .find(|w| {
                let b = bounds(w);
                b.x() < archive.x()
                    && (b.y() + b.height() / 2.0 - (archive.y() + archive.height() / 2.0)).abs()
                        < 8.0
            })
            .cloned()
            .expect("the disabled row's icon");
        Seen {
            title: bounds(&title).x() + pad,
            accessory: (
                accessory.x(),
                accessory.y(),
                accessory.width(),
                accessory.height(),
            ),
            disabled_tint: GtkTestDriver::icon_tint(&icon).expect("a tinted icon"),
        }
    };
    let composed = seen(BuildRows::All);
    let native = seen(BuildRows::Visible);
    println!("table lists-pair: composed {composed:?}, native {native:?}");
    assert!(
        (composed.title - native.title).abs() <= 0.5,
        "the title's text starts at {} natively, {} composed",
        native.title,
        composed.title
    );
    let (c, n) = (composed.accessory, native.accessory);
    assert!(
        (c.0 + c.2 - (n.0 + n.2)).abs() <= 0.5 && (c.1 - n.1).abs() <= 0.5,
        "the accessory at {n:?} natively, {c:?} composed"
    );
    let close = composed
        .disabled_tint
        .iter()
        .zip(native.disabled_tint)
        .all(|(a, b)| (a - b).abs() < 0.01);
    assert!(
        close,
        "the disabled row's icon tinted {:?} natively, {:?} composed",
        native.disabled_tint, composed.disabled_tint
    );
}

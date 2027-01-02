//! Native tests of the drawn table (W6-F): input through the platform's
//! message delivery, readbacks from what the table holds and drew, and UI
//! Automation as a client sees it.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use aluminium_core::components::content::{Activation, BuildRows, Cell, Table, TableColumn};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    CornerRadii, Event, Key, Modifiers, RowRange, WidgetId, WidgetKind, WindowId,
};

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::WindowsAndMessaging::{WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE};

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
            table = if multiple {
                table.multi_selection(signal(Vec::<u32>::new()))
            } else {
                table.selection(signal(None::<u32>))
            };
            table.into()
        })
        .size(420.0, 400.0),
    )
}

/// The window table `id`'s rows are drawn in, and how high row 0 is, points.
pub(in super::super) fn rows_window(
    driver: &Win32TestDriver,
    id: WidgetId,
) -> (windows::Win32::Foundation::HWND, f32) {
    let tables = driver.session().shared.tables.borrow();
    let t = &tables.tables[&id];
    (t.body, t.state.height_of(0))
}

/// How wide column `n` of table `id` is, points.
pub(in super::super) fn width_of(driver: &Win32TestDriver, id: WidgetId, n: usize) -> f32 {
    let tables = driver.session().shared.tables.borrow();
    tables.tables[&id].state.width_of(n)
}

/// The title of table `id` that the keys go to.
pub(in super::super) fn title(driver: &Win32TestDriver, id: WidgetId) -> Option<usize> {
    let tables = driver.session().shared.tables.borrow();
    super::head::title(&tables.tables[&id])
}

/// How far down table `id` is scrolled, points.
pub(in super::super) fn offset(driver: &Win32TestDriver, id: WidgetId) -> f64 {
    let tables = driver.session().shared.tables.borrow();
    tables.tables[&id].state.offset()
}

/// How far table `id` is scrolled sideways, points.
pub(in super::super) fn sideways(driver: &Win32TestDriver, id: WidgetId) -> f64 {
    let tables = driver.session().shared.tables.borrow();
    tables.tables[&id].state.sideways()
}

/// Scroll table `id` to `to` points, as the wheel does.
pub(in super::super) fn scroll_to(
    shared: &std::rc::Rc<super::super::content::Win32Content>,
    id: WidgetId,
    to: f64,
) {
    super::input::scroll(shared, id, super::input::Scroll::To(to));
}

/// Whether table `id` shows its focus ring while it has the focus.
pub(in super::super) fn shows_ring(driver: &Win32TestDriver, id: WidgetId) -> bool {
    driver.session().shared.tables.borrow().tables[&id].cues
}

/// Table `id` shows its focus ring no longer, as after a press of the pointer.
pub(in super::super) fn hide_ring(driver: &Win32TestDriver, id: WidgetId) {
    let shared = &driver.session().shared;
    let _ = super::with(shared, id, |t| {
        t.cues = false;
        t.state.dirty = true;
    });
    super::invalidate(shared, id);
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

/// The render times of `frames`, sorted.
fn renders(frames: Vec<aluminium_core::inspect::FrameTime>) -> Vec<Duration> {
    let mut times: Vec<Duration> = frames.iter().map(|f| f.render).collect();
    times.sort();
    times
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// Columns that share the width end where a row's focus ring does, short of
/// the scroll indicator: the ring does not run into the last column's text.
/// With few rows too, so that they stay as rows come and go.
#[test]
fn shared_columns_end_clear_of_the_scroll_indicator() {
    let _serial = serial();
    for count in [3, 1_000] {
        let mut driver = start(native(machines(count, false)));
        let id = table_of(&driver);
        driver.pump(SETTLE);
        let tables = driver.session().shared.tables.borrow();
        let state = &tables.tables[&id].state;
        let (columns, width) = (state.columns_width(), state.viewport().0);
        let clear = f64::from(super::super::overlay_scroll::CLEARANCE);
        assert!(
            (columns - (width - clear)).abs() < 0.51,
            "{count} rows: {columns} of {width} points"
        );
    }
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
        driver.frame_times().unwrap();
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
        let jump = renders(driver.frame_times().unwrap());
        // Then a notch at a time (three rows), as a wheel scrolls.
        let mut top = count / 2;
        for _ in 0..30 {
            top += 3;
            driver.scroll_table(id, top).expect("scroll a notch");
            driver.pump(Duration::from_millis(20));
        }
        assert_frames_whole(&mut driver, id);
        let notches = renders(driver.frame_times().unwrap());
        println!(
            "table timing: {count} rows: mount {:.1} ms; jump to row {} {:.1} ms \
             ({} frames, render max {:.2} ms); 30 notches: {} frames, \
             render median {:.2} ms, max {:.2} ms",
            ms(mount),
            count / 2,
            ms(scroll),
            jump.len(),
            ms(jump.last().copied().unwrap_or_default()),
            notches.len(),
            ms(notches.get(notches.len() / 2).copied().unwrap_or_default()),
            ms(notches.last().copied().unwrap_or_default()),
        );
        assert!(
            notches.len() >= 15,
            "only {} frames for 30 notches",
            notches.len()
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
    let has = |d: &Win32TestDriver, row: u32| {
        d.table_selection(id)
            .unwrap()
            .ranges
            .iter()
            .any(|r| (r.first..r.first + r.count).contains(&row))
    };
    let lead = |d: &Win32TestDriver| d.table_selection(id).unwrap().lead;
    // Row 2 is disabled: the rows here keep clear of it.
    driver.click_table_row(id, 3, Modifiers::NONE).unwrap();
    driver.click_table_row(id, 5, Modifiers::SHIFT).unwrap();
    assert_eq!(sel(&driver), (vec![RowRange::new(3, 3).unwrap()], Some(5)));
    driver.click_table_row(id, 7, Modifiers::CONTROL).unwrap();
    assert!(has(&driver, 7) && has(&driver, 3), "Ctrl-click adds a row");
    driver.click_table_row(id, 8, Modifiers::SHIFT).unwrap();
    // From the anchor the Ctrl-click moved to (7), not the first one (3).
    assert!(has(&driver, 7) && has(&driver, 8) && !has(&driver, 6));
    assert_eq!(lead(&driver), Some(8));
    driver.key_press(W, Key::Space, Modifiers::CONTROL).unwrap();
    driver.pump(SETTLE);
    assert!(!has(&driver, 8), "Ctrl-Space takes the lead row out");
    assert!(has(&driver, 7));
    assert_eq!(lead(&driver), Some(8));
    driver.key_press(W, Key::Space, Modifiers::CONTROL).unwrap();
    driver.pump(SETTLE);
    assert!(has(&driver, 8), "Ctrl-Space puts the lead row back");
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
    if !super::super::tests_text_service::may_compose() {
        return;
    }
    let mut driver = start(notes(200));
    let id = table_of(&driver);
    let field = hosted(&driver, WidgetKind::TextInput, 2);
    driver.perform(field, NativeAction::Focus);
    driver.perform(field, NativeAction::SetText("kept".into()));
    driver.pump(SETTLE);
    let text = |d: &Win32TestDriver| d.snapshot(field).and_then(|s| s.text);
    // Out of view and back: the text and the focus stay.
    driver.scroll_table(id, 150).unwrap();
    assert!(!driver.table_rows_in_view(id).unwrap().contains(&2));
    assert_eq!(text(&driver).as_deref(), Some("kept"));
    assert_eq!(driver.focused(), Some(field));
    driver.scroll_table(id, 0).unwrap();
    assert_eq!(text(&driver).as_deref(), Some("kept"));
    assert_eq!(driver.focused(), Some(field));
    // A composition under way survives the same trip.
    driver.compose_text(field, "かな").unwrap();
    assert!(composing(&driver, field));
    driver.scroll_table(id, 150).unwrap();
    driver.pump(SETTLE);
    // Its place is another row's now; the field is still there, composing.
    assert!(driver.widgets().contains(&field), "the field went");
    assert!(composing(&driver, field), "the composition ended");
    assert_eq!(driver.focused(), Some(field));
    assert_eq!(text(&driver).as_deref(), Some("かな"));
    let visible = driver.snapshot(field).map(|s| !s.hidden);
    assert_eq!(visible, Some(true), "a pinned host is never hidden");
    driver.scroll_table(id, 0).unwrap();
    driver.pump(SETTLE);
    assert!(composing(&driver, field), "the composition ended");
    driver.commit_composition(field, "仮名").unwrap();
    assert!(!composing(&driver, field));
    assert_eq!(text(&driver).as_deref(), Some("仮名"));
    assert_eq!(driver.focused(), Some(field));
    assert!(driver.take_error().is_none());
}

/// A cell's text is centred in its row as the core lays out a composed
/// row's label: a half pixel rounds down the page (`lists-pair`: a
/// one-line title, 19 px in a 40 px row, starts 11 px down, not 10).
#[test]
fn a_cells_text_centres_as_the_layout_rounds() {
    use super::paint::centred;
    assert_eq!(centred(0, 40, 19), 11);
    assert_eq!(centred(100, 59, 35), 112);
    assert_eq!(centred(0, 40, 20), 10);
}

/// The header's background is laid once, rounded at the top only: a
/// translucent one laid twice showed a lighter band in its lower half
/// (W6-F: the dark `tables-scrolled` header).
#[test]
fn the_headers_background_is_laid_once() {
    use super::super::draw::Mark;
    use super::super::palette::resolve;
    use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
    let _serial = serial();
    let driver = start(machines(20, false));
    let id = table_of(&driver);
    let shared = &driver.session().shared;
    let st = shared.state.borrow();
    let tables = shared.tables.borrow();
    let t = tables.tables.get(&id).expect("the table");
    let palette = super::super::widget_procs::palette_at(&st, t.hwnd);
    let mut all = windows::Win32::Foundation::RECT::default();
    // SAFETY: a live window of this thread.
    unsafe { GetClientRect(t.hwnd, &mut all).unwrap() };
    let (mut marks, mut texts) = (Vec::new(), Vec::new());
    let dpi = super::dpi_of(shared, t.hwnd);
    super::paint::table_marks(t, &all, dpi, palette, &mut marks, &mut texts);
    let header = resolve(t.state.look.as_ref().unwrap().header.background, palette);
    let bottom = all.bottom as f32;
    let in_band = |r: &windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F| r.bottom < bottom;
    let fills: Vec<CornerRadii> = marks
        .iter()
        .filter_map(|m| match m {
            // In the header's band: not the table's own background, which
            // may be the same colour and fills the whole table.
            Mark::Fill { color, rect, .. } if *color == header && in_band(rect) => {
                Some(CornerRadii::default())
            }
            Mark::FillCorners { color, radii, rect } if *color == header && in_band(rect) => {
                Some(*radii)
            }
            _ => None,
        })
        .collect();
    assert_eq!(fills.len(), 1, "the header's fills: {fills:?}");
    let bottom = (fills[0].bottom_right, fills[0].bottom_left);
    assert_eq!(bottom, (0.0, 0.0), "flat at the bottom");
}

/// A hosted view lies on its row's fill over the table's background, as
/// the body painted them: a view in the selected row on the selection's
/// colour, one in another row on the table's (W6-F: the Win32 list's
/// chevrons sat in boxes of the window's face).
#[test]
fn a_hosted_view_lies_on_its_rows_fill() {
    use super::super::palette::composite;
    use super::super::palette::resolve;
    let _serial = serial();
    let app = App::new().window(
        Window::new("Notes", move || {
            Table::new(move || (0..20).collect(), |i: &u32| *i)
                .label("Notes")
                .column(TableColumn::new("name", "Name", |i: &u32| {
                    Cell::text(format!("Machine {i}"))
                }))
                .column(TableColumn::new("note", "Note", |_: &u32| {
                    Cell::view(TextInput::new)
                }))
                .selection(signal(Some(0u32)))
                .into()
        })
        .size(420.0, 400.0),
    );
    let mut driver = start(app);
    let id = table_of(&driver);
    let (selected, other) = (
        hosted(&driver, WidgetKind::TextInput, 0),
        hosted(&driver, WidgetKind::TextInput, 1),
    );
    assert!(
        pump_until(&mut driver, Duration::from_secs(5), |d| {
            d.session()
                .shared
                .state
                .borrow()
                .cell_fills
                .contains_key(&id.0)
        }),
        "the body never painted"
    );
    let shared = &driver.session().shared;
    let st = shared.state.borrow();
    let tables = shared.tables.borrow();
    let t = tables.tables.get(&id).expect("the table");
    let look = t.state.look.as_ref().expect("a look");
    let palette = super::super::widget_procs::palette_at(&st, t.hwnd);
    let table = composite(resolve(look.background, palette), palette.face());
    let on = |row| composite(resolve(row, palette), table);
    let behind = |w: WidgetId| super::super::behind::behind(&st, w).color(palette.face());
    let row = look.selected_unfocused.background;
    assert_ne!(on(row), table, "the selection has a fill of its own");
    assert_eq!(behind(selected), on(row), "the selected row's view");
    // The runner's own pointer may rest on it.
    let hovered = t.state.hovered == Some(1);
    let row = if hovered { &look.hovered } else { &look.row };
    let expected = on(row.background);
    assert_eq!(behind(other), expected, "another row's view: {hovered}");
}

/// With one click to activate: a press dragged to another row, or let go
/// outside the table, activates nothing, and neither does one whose row was
/// taken out while the button was down.
#[test]
fn a_row_is_activated_at_the_release_on_it() {
    let _serial = serial();
    let activated = Rc::new(RefCell::new(Vec::<u32>::new()));
    let heard = activated.clone();
    let list = Rc::new(RefCell::new(None::<Signal<Vec<u32>>>));
    let given = list.clone();
    let mut driver = start(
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
                    .activation(Activation::SingleClick)
                    .on_activate(move |rows: Vec<u32>| heard.borrow_mut().extend(rows))
                    .into()
            })
            .size(420.0, 400.0),
        ),
    );
    let id = table_of(&driver);
    let row = |d: &Win32TestDriver, index: u32| {
        let shared = &d.session().shared;
        super::driver::row_point(shared, id, index).expect("in view")
    };
    let send = |d: &mut Win32TestDriver, at: (POINT, HWND), msg: u32| {
        let (point, root) = at;
        d.shell.held_buttons = usize::from(msg != WM_LBUTTONUP); // `MK_LBUTTON`
        d.mouse_at(root, point, msg, Modifiers::NONE).unwrap();
        d.pump(SETTLE);
    };
    let (three, seven) = (row(&driver, 3), row(&driver, 7));
    send(&mut driver, three, WM_LBUTTONDOWN);
    assert!(activated.borrow().is_empty(), "the button is down");
    send(&mut driver, three, WM_LBUTTONUP);
    assert_eq!(*activated.borrow(), [3]);

    let mut outside = three;
    outside.0.x -= 200;
    for end in [seven, outside] {
        send(&mut driver, three, WM_LBUTTONDOWN);
        send(&mut driver, end, WM_MOUSEMOVE);
        send(&mut driver, end, WM_LBUTTONUP);
        assert_eq!(*activated.borrow(), [3], "a drag activated a row");
    }

    let five = row(&driver, 5);
    send(&mut driver, five, WM_LBUTTONDOWN);
    let rows = list.borrow().expect("built");
    rows.update(|rows| rows.retain(|r| *r != 5));
    let batch = driver.core().flush();
    driver.apply_mutations(batch).unwrap();
    super::super::dispatch::pump(&driver.session().shared.shell.shared);
    driver.pump(SETTLE);
    send(&mut driver, five, WM_LBUTTONUP);
    assert_eq!(*activated.borrow(), [3], "the row that came was activated");
    assert!(driver.take_error().is_none());
}

/// The middle of the thumb of `slider`, in its window.
fn thumb(driver: &Win32TestDriver, slider: WidgetId) -> (f32, f32) {
    use windows::Win32::Foundation::{POINT, RECT};
    use windows::Win32::Graphics::Gdi::MapWindowPoints;
    use windows::Win32::UI::Controls::TBM_GETTHUMBRECT;
    use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
    let hwnd = driver.session().shared.state.borrow().widgets[&slider.0].hwnd;
    let root = driver.window_hwnd(W).unwrap();
    let scale = driver.window_scale(W);
    let mut thumb = RECT::default();
    // SAFETY: a live trackbar; the rect is valid for the reply.
    unsafe {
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
    }
}

/// A hosted slider held mid-drag holds its row (`RowHeld`) while it is
/// scrolled out of view, and lets go when the drag ends.
#[test]
fn a_hosted_slider_mid_drag_holds_its_row() {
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
    let (x, y) = thumb(&driver, slider);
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

/// A slider that goes in the middle of its drag lets go of its row,
/// and the drag of the one that is there next holds the row again.
#[test]
fn a_hosted_slider_that_goes_mid_drag_lets_go_of_its_row() {
    let _serial = serial();
    let there = signal(true);
    let mut driver = start(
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
    let id = table_of(&driver);
    let held = |events: Vec<Event>| -> Vec<bool> {
        let of = |e: &Event| match e {
            Event::RowHeld { id: t, held, .. } if *t == id => Some(*held),
            _ => None,
        };
        events.iter().filter_map(of).collect()
    };
    let show = |driver: &mut Win32TestDriver, on: bool| {
        there.set(on);
        let batch = driver.core().flush();
        driver.apply_mutations(batch).unwrap();
        super::super::dispatch::pump(&driver.session().shared.shell.shared);
        driver.pump(SETTLE);
    };
    for round in 0..2 {
        let slider = hosted(&driver, WidgetKind::Slider, 1);
        let (x, y) = thumb(&driver, slider);
        driver.take_events();
        driver
            .pointer_down(W, (x, y), PointerButton::Primary, Modifiers::NONE)
            .unwrap();
        driver
            .pointer_move(W, (x + 20.0, y), Modifiers::NONE)
            .unwrap();
        driver.pump(SETTLE);
        assert_eq!(held(driver.take_events()), [true], "round {round}");
        show(&mut driver, false);
        assert!(!driver.widgets().contains(&slider), "round {round}");
        assert_eq!(held(driver.take_events()), [false], "round {round}");
        driver
            .pointer_up(W, (x + 20.0, y), PointerButton::Primary, Modifiers::NONE)
            .unwrap();
        driver.pump(SETTLE);
        assert_eq!(held(driver.take_events()), [] as [bool; 0], "round {round}");
        show(&mut driver, true);
    }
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

/// The driver's wheel reaches a table that another window, of another
/// program say, covers: it puts its own window in front first, as for a click.
#[test]
fn the_drivers_wheel_reaches_a_covered_table() {
    use windows::core::w;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WS_EX_NOACTIVATE, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
    };
    let _serial = serial();
    let mut driver = start(machines(200, false));
    let id = table_of(&driver);
    let r = super::super::tests::screen_rect(driver.hwnd(id).unwrap());
    // SAFETY: a plain window of this thread, destroyed below.
    let cover = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            w!("STATIC"),
            None,
            WS_POPUP | WS_VISIBLE,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            None,
            None,
            None,
            None,
        )
    }
    .unwrap();
    driver.pump(SETTLE);
    let scrolled = driver.scroll_table(id, 100);
    // SAFETY: the window created above.
    let _ = unsafe { DestroyWindow(cover) };
    assert_eq!(scrolled, Ok(()));
    assert!(offset(&driver, id) > 0.0);
}

//! Native tests of the polish contract (`docs/design/POLISH_CONTRACT.md`):
//! what is drawn on and round a control keeps clear of the rest, read from
//! the window as it is painted. The same checks run on a composed list, a
//! sidebar and a drawn table, which must come out alike.

use aluminium_core::components::content::{Cell, ListSizing, ListStyle, Table, TableColumn};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    AccessibilityRole, Appearance, Prop, WidgetId, WidgetKind, WindowId,
};

use windows::Win32::Foundation::{LPARAM, RECT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus, VK_TAB};
use windows::Win32::UI::WindowsAndMessaging::{
    PostMessageW, SendMessageW, SetCursorPos, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL,
};

use super::driver::Win32TestDriver;
use super::list_focus::client_in;
use super::palette::high_contrast;
use super::table::tests::rows_window;
use super::tests::{nth, screen_rect, serial, start, SETTLE};
use super::tests_buttons::Shot;
use super::tests_primitives::focus_cues;

const W: WindowId = WindowId(1);
const SCALES: [f32; 3] = [1.0, 1.5, 2.0];
/// Fluent's ring on a light window, over white: its outer stroke.
const RING: u32 = 0x1A1A1A;

fn channels(c: u32) -> [i32; 3] {
    [16, 8, 0].map(|s| ((c >> s) & 0xFF) as i32)
}

/// The largest difference of a channel.
fn apart(a: u32, b: u32) -> i32 {
    let (a, b) = (channels(a), channels(b));
    (0..3).map(|i| (a[i] - b[i]).abs()).max().unwrap_or(0)
}

fn ring(pixel: u32) -> bool {
    apart(pixel, RING) <= 10
}

/// What shows rows.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Rows {
    List(ListStyle),
    Table,
}

const ROWS: [Rows; 3] = [
    Rows::List(ListStyle::Plain),
    Rows::List(ListStyle::Sidebar),
    Rows::Table,
];

/// `count` rows, "Machine 0" and on, the first selected.
fn rows_app(kind: Rows, count: usize) -> App {
    App::new().window(
        Window::new("Rows", move || {
            let picked = signal(Some(0usize));
            let rows: View = match kind {
                Rows::Table => Table::new(move || (0..count).collect(), |i: &usize| *i)
                    .label("Machines")
                    .column(TableColumn::new("name", "Machine", |i: &usize| {
                        Cell::text(format!("Machine {i}"))
                    }))
                    .selection(picked)
                    .into(),
                Rows::List(style) => List::new(
                    move || (0..count).collect::<Vec<_>>(),
                    |row| *row,
                    |row| ListRow::new(format!("Machine {row}")),
                )
                .label("Machines")
                .style(style)
                .sizing(ListSizing::Fill)
                .selection(picked)
                .into(),
            };
            Column::new().padding(12.0).child(rows).into()
        })
        .size(320.0, 360.0),
    )
}

/// The app, light, at `scale`, its list or table focused by the keyboard.
fn focused(kind: Rows, count: usize, scale: f32) -> (Win32TestDriver, WidgetId) {
    shown(start(rows_app(kind, count)), kind, scale)
}

/// The same for a driver of an app like [`rows_app`]'s.
fn shown(mut driver: Win32TestDriver, kind: Rows, scale: f32) -> (Win32TestDriver, WidgetId) {
    driver.set_system_appearance(Some(Appearance::Light));
    driver.simulate_scale(W, scale).unwrap();
    let id = match kind {
        Rows::Table => nth(&driver, WidgetKind::Table, 0),
        Rows::List(_) => with_role(&driver, AccessibilityRole::List)[0],
    };
    driver.perform(id, NativeAction::Focus);
    focus_cues(&mut driver, true);
    driver.pump(SETTLE);
    assert_eq!(driver.focused(), Some(id));
    (driver, id)
}

fn with_role(driver: &Win32TestDriver, role: AccessibilityRole) -> Vec<WidgetId> {
    let st = driver.session().shared.state.borrow();
    let mut found: Vec<WidgetId> = driver
        .widgets()
        .into_iter()
        .filter(|id| st.content.widgets[&id.0].a11y.role == Some(role))
        .collect();
    found.sort_by_key(|id| screen_rect(st.content.widgets[&id.0].hwnd).top);
    found
}

/// The first row, on the screen.
fn first_row(driver: &Win32TestDriver, kind: Rows, id: WidgetId) -> RECT {
    if kind != Rows::Table {
        let row = with_role(driver, AccessibilityRole::ListItem)[0];
        return screen_rect(driver.hwnd(row).unwrap());
    }
    let (body, height) = rows_window(driver, id);
    let mut rect = client_in(body, None).unwrap();
    rect.bottom = rect.top + (height * driver.window_scale(W)).round() as i32;
    rect
}

/// The first column from `from` with text in it: much darker than the
/// row's fill.
fn text_at(shot: &Shot, from: i32) -> i32 {
    let fill = shot.at(shot.w * 3 / 4, shot.h / 2);
    let dark = |x: i32| (shot.h / 4..shot.h * 3 / 4).any(|y| apart(shot.at(x, y), fill) > 110);
    (from..shot.w / 2).find(|x| dark(*x)).expect("text")
}

/// W1: nothing is painted between a focused row's edge and the depth of its
/// ring, not even its selection marker, which starts there; its text starts
/// 12 points in, under its column's title; and lists, sidebars and tables
/// agree on all of it.
#[test]
fn a_rows_marker_and_text_keep_clear_of_its_ring() {
    let _serial = serial();
    if high_contrast() {
        return;
    }
    for scale in SCALES {
        let mut texts = Vec::new();
        let mut markers = Vec::new();
        for kind in ROWS {
            let what = format!("{kind:?} at {scale}");
            let (driver, id) = focused(kind, 4, scale);
            let rect = first_row(&driver, kind, id);
            let shot = Shot::at_screen(&driver, rect);
            let px = |pt: f32| (pt * scale).round() as i32;
            // The ring's leading edge is whole, from corner to corner.
            for y in px(6.0)..shot.h - px(6.0) {
                for x in 0..px(2.0) {
                    let c = shot.at(x, y);
                    assert!(ring(c), "{what}: {c:06x} on the ring at ({x}, {y})");
                }
            }
            // Past the ring and its keyline: the marker, in the accent.
            let fill = shot.at(shot.w * 3 / 4, shot.h / 2);
            let depth = px(2.0) + px(1.0);
            let marked = |x: &i32| apart(shot.at(*x, shot.h / 2), fill) > 60;
            let marker = (depth - 1..px(8.0)).find(marked).expect("a marker");
            assert!(marker >= depth, "{what}: the marker starts at {marker}");
            markers.push(marker);
            let end = (marker..).find(|x| !marked(x)).unwrap();
            let text = text_at(&shot, end + 1);
            // A letter starts a little into its own box.
            assert!(
                (px(12.0)..=px(15.0)).contains(&text),
                "{what}: the text starts at {text}"
            );
            if kind == Rows::Table {
                let table = screen_rect(driver.hwnd(id).unwrap());
                let header = RECT {
                    bottom: rect.top - px(3.0),
                    top: table.top + px(3.0),
                    ..rect
                };
                let title = text_at(&Shot::at_screen(&driver, header), px(4.0));
                assert_eq!(title, text, "{what}: the title is over its cells");
            }
            texts.push(text);
        }
        let alike = |of: &[i32]| of.iter().all(|x| (x - of[0]).abs() <= 1);
        assert!(alike(&texts), "at {scale}: the texts start at {texts:?}");
        assert!(alike(&markers), "at {scale}: the markers at {markers:?}");
    }
}

/// The same wherever along its track the thumb is.
fn heat_at(driver: &Win32TestDriver, kind: Rows, id: WidgetId) {
    if kind != Rows::Table {
        return heat(driver, kind, id);
    }
    let (body, _) = rows_window(driver, id);
    let r = client_in(body, Some(body)).unwrap();
    let (x, y) = (
        r.right - (6.0 * driver.window_scale(W)) as i32,
        r.bottom / 2,
    );
    let at = LPARAM(((y << 16) | x) as isize);
    // SAFETY: a plain message to a live window of this thread.
    unsafe { SendMessageW(body, WM_MOUSEMOVE, Some(WPARAM(0)), Some(at)) };
}

/// Put the pointer on the thumb of `id`'s scroll bar: it widens.
fn heat(driver: &Win32TestDriver, kind: Rows, id: WidgetId) {
    let (hwnd, at) = match kind {
        Rows::Table => {
            let (body, _) = rows_window(driver, id);
            let r = client_in(body, Some(body)).unwrap();
            let (x, y) = (r.right - 4, 10);
            (body, (y << 16) | x)
        }
        Rows::List(_) => {
            let scroll = nth(driver, WidgetKind::Scroll, 0);
            let st = driver.session().shared.state.borrow();
            (st.content.widgets[&scroll.0].indicator, (2 << 16) | 1)
        }
    };
    // SAFETY: a plain message to a live window of this thread.
    unsafe {
        SendMessageW(
            hwnd,
            WM_MOUSEMOVE,
            Some(WPARAM(0)),
            Some(LPARAM(at as isize)),
        );
    }
}

/// How many pixels of the thumb there are along row `y`.
fn thumb_width(shot: &Shot, y: i32) -> i32 {
    thumb(shot, y).count() as i32
}

/// How far from the right the thumb reaches along row `y`.
fn thumb_from_right(shot: &Shot, y: i32) -> i32 {
    thumb(shot, y).next().map_or(0, |x| shot.w - x)
}

/// The columns of the thumb along row `y`, near the right edge.
fn thumb(shot: &Shot, y: i32) -> impl Iterator<Item = i32> + '_ {
    let color = super::overlay_scroll::color(super::palette::Palette::Light);
    let color = u32::from_be_bytes([0, color.r, color.g, color.b]);
    (shot.w - (16.0 * shot.scale) as i32..shot.w)
        .filter(move |x| apart(shot.at(*x, y), color) <= 12)
}

/// W1, W3: the ring round a row ends before the scroll thumb, at the width
/// the thumb has under the pointer, so that it is whole and in the same
/// place at rest and hot.
#[test]
fn a_rows_ring_ends_before_the_widest_thumb() {
    let _serial = serial();
    if high_contrast() {
        return;
    }
    for scale in SCALES {
        for kind in ROWS {
            let what = format!("{kind:?} at {scale}");
            let (driver, id) = focused(kind, 60, scale);
            let px = |pt: f32| (pt * scale).round() as i32;
            let rect = first_row(&driver, kind, id);
            let trailing = |shot: &Shot| {
                // The ring's trailing edge: the last ring pixel of the row's
                // upper part, above its text.
                let y = px(8.0);
                let last = (shot.w / 2..shot.w).rev().find(|x| ring(shot.at(*x, y)));
                let last = last.unwrap_or_else(|| panic!("{what}: no trailing edge"));
                for y in px(6.0)..shot.h - px(6.0) {
                    for x in last + 1 - px(2.0)..=last {
                        let c = shot.at(x, y);
                        assert!(ring(c), "{what}: {c:06x} on the ring at ({x}, {y})");
                    }
                }
                last
            };
            let rest = Shot::at_screen(&driver, rect);
            let middle = rest.h / 2;
            let ends = trailing(&rest);
            assert!(thumb_width(&rest, middle) >= px(2.0), "{what}: no thumb");
            heat(&driver, kind, id);
            let hot = Shot::at_screen(&driver, rect);
            let wide = thumb_width(&hot, middle);
            assert!(wide >= px(5.0), "{what}: the thumb is not hot: {wide}");
            assert_eq!(trailing(&hot), ends, "{what}: the ring moved");
            let thumb = hot.w - thumb_from_right(&hot, middle);
            assert!(
                ends < thumb,
                "{what}: it ends at {ends}, the thumb is at {thumb}"
            );
        }
    }
}

/// Scrolled by the wheel, then by dragging the thumb, a focused row at the
/// edge keeps its ring while all of it is in view, then gives it to the list
/// or table, and has it back: at every step there is one ring, whole.
#[test]
fn the_wheel_and_the_thumb_move_a_ring_at_the_edge() {
    let _serial = serial();
    if high_contrast() {
        return;
    }
    for kind in ROWS {
        let (mut driver, id) = focused(kind, 60, 1.0);
        // The thumb goes where this test sends it: a move that Windows makes
        // of a pointer that went elsewhere (a runner's does) is no drag.
        driver.driving_pointer = true;
        let view = match kind {
            Rows::Table => rows_window(&driver, id).0,
            Rows::List(_) => driver.hwnd(nth(&driver, WidgetKind::Scroll, 0)).unwrap(),
        };
        let top = screen_rect(view).top;
        // Whether the ring is round everything: its leading edge, down there.
        let around = |driver: &Win32TestDriver| {
            let shot = Shot::of(driver, id);
            let edge = |x: i32| (shot.h / 2..shot.h - 12).all(|y| ring(shot.at(x, y)));
            let (first, second) = (edge(0), edge(1));
            assert_eq!(first, second, "{kind:?}: part of the ring");
            first
        };
        let offset = |driver: &Win32TestDriver| match kind {
            Rows::Table => super::table::tests::offset(driver, id) as i32,
            Rows::List(_) => {
                let scroll = nth(driver, WidgetKind::Scroll, 0);
                super::frames::snapshot_scroll(&driver.session().shared, scroll)
                    .unwrap()
                    .0
            }
        };
        let wheel = |driver: &mut Win32TestDriver, delta: i16| {
            let r = screen_rect(view);
            let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
            let at = LPARAM(((y as isize) << 16) | (x as isize & 0xFFFF));
            let turn = WPARAM((delta as u16 as usize) << 16);
            // SAFETY: a post to a live window of this thread.
            unsafe { PostMessageW(Some(view), WM_MOUSEWHEEL, turn, at) }.unwrap();
            driver.pump(SETTLE);
        };
        assert!(!around(&driver), "{kind:?}: round the row");
        wheel(&mut driver, -120);
        assert!(offset(&driver) > 0, "{kind:?}: the wheel scrolls");
        assert!(around(&driver), "{kind:?}: the row is cut off");
        wheel(&mut driver, 120);
        assert_eq!(offset(&driver), 0, "{kind:?}: the wheel scrolls back");
        assert!(!around(&driver), "{kind:?}: all of the row again");
        // Drag the thumb down by 40 points, then up again.
        let (bar, x) = match kind {
            Rows::Table => (view, screen_rect(view).right - 4),
            Rows::List(_) => {
                let scroll = nth(&driver, WidgetKind::Scroll, 0);
                let bar =
                    driver.session().shared.state.borrow().content.widgets[&scroll.0].indicator;
                let r = screen_rect(bar);
                (bar, (r.left + r.right) / 2)
            }
        };
        let mouse = |message: u32, y: i32| {
            let r = screen_rect(bar);
            let at = LPARAM((((y - r.top) as isize) << 16) | ((x - r.left) as isize & 0xFFFF));
            // SAFETY: the pointer, and a message to a live window of this
            // thread; a scroll view's thumb reads where the pointer is.
            unsafe {
                SetCursorPos(x, y).unwrap();
                SendMessageW(bar, message, Some(WPARAM(0)), Some(at));
            }
        };
        let grip = top + 12;
        mouse(WM_LBUTTONDOWN, grip);
        for (to, whole) in [(grip + 40, true), (grip, false)] {
            mouse(WM_MOUSEMOVE, to);
            driver.pump(SETTLE);
            let at = offset(&driver);
            assert_eq!(at > 0, whole, "{kind:?}: dragged to {to}, at {at}");
            assert_eq!(around(&driver), whole, "{kind:?}: the ring at {to}");
        }
        mouse(WM_LBUTTONUP, grip);
        driver.pump(SETTLE);
        assert_eq!(driver.focused(), Some(id), "{kind:?}: the focus stays");
    }
}

/// With its row out of view, or none, the ring is round the table, header
/// and all, as it is round a list; and it is back on the row with it.
#[test]
fn a_tables_ring_is_round_it_when_its_row_is_out_of_view() {
    let _serial = serial();
    if high_contrast() {
        return;
    }
    for scale in SCALES {
        let (mut driver, id) = focused(Rows::Table, 60, scale);
        let px = |pt: f32| (pt * scale).round() as i32;
        let around = |driver: &Win32TestDriver| {
            let shot = Shot::of(driver, id);
            // A row cut off at the edge shows through the stroke, which is
            // a little translucent.
            let is = |x, y| apart(shot.at(x, y), RING) <= 26;
            let at = px(2.0) - 1;
            let clear = px(12.0);
            let down = || clear..shot.h - clear;
            let across = || clear..shot.w - clear;
            [
                across().all(|x| is(x, at)),
                across().all(|x| is(x, shot.h - 1 - at)),
                down().all(|y| is(at, y)),
                down().all(|y| is(shot.w - 1 - at, y)),
            ]
        };
        assert!(!around(&driver)[0], "at {scale}: round the row");
        driver.scroll_table(id, 30).unwrap();
        driver.pump(SETTLE);
        assert_eq!(around(&driver), [true; 4], "at {scale}: scrolled away");
        driver.scroll_table(id, 0).unwrap();
        driver.pump(SETTLE);
        assert!(!around(&driver)[0], "at {scale}: scrolled back");
    }
}

/// A view hosted in the focused row's cell lies over the row, and leaves the
/// row's ring whole; it has its own edges back when the ring moves on.
#[test]
fn a_hosted_view_leaves_its_rows_ring_whole() {
    let _serial = serial();
    if high_contrast() {
        return;
    }
    for scale in SCALES {
        let mut driver = start(
            App::new().window(
                Window::new("Hosted", || {
                    Table::new(|| (0..3).collect(), |i: &u32| *i)
                        .label("Hosted")
                        .column(TableColumn::new("name", "Name", |i: &u32| {
                            Cell::text(format!("Machine {i}"))
                        }))
                        .column(TableColumn::new("fill", "Fill", |_: &u32| {
                            Cell::view(|| Surface::new().grow().background(Rgba::rgb(20, 40, 220)))
                        }))
                        .selection(signal(Some(0u32)))
                        .into()
                })
                .size(320.0, 240.0),
            ),
        );
        driver.set_system_appearance(Some(Appearance::Light));
        driver.simulate_scale(W, scale).unwrap();
        let id = nth(&driver, WidgetKind::Table, 0);
        driver.perform(id, NativeAction::Focus);
        focus_cues(&mut driver, true);
        driver.pump(SETTLE);
        let px = |pt: f32| (pt * scale).round() as i32;
        let hosted = nth(&driver, WidgetKind::Surface, 0);
        // How much of the row's top edge the ring has, over the hosted view.
        let whole = |driver: &Win32TestDriver| {
            let row = Shot::at_screen(driver, first_row(driver, Rows::Table, id));
            let over = screen_rect(driver.hwnd(hosted).unwrap());
            let left = over.left - first_row(driver, Rows::Table, id).left;
            let columns = left + px(2.0)..(left + over.right - over.left - px(12.0)).min(row.w);
            assert!(columns.len() > 20, "at {scale}: the view is {columns:?}");
            let on = |x: i32| (0..px(2.0)).all(|y| ring(row.at(x, y)));
            let some = columns.clone().any(on);
            assert_eq!(columns.clone().all(on), some, "at {scale}: part of it");
            some
        };
        assert!(whole(&driver), "at {scale}: over the hosted view");
        focus_cues(&mut driver, false);
        super::table::tests::hide_ring(&driver, id);
        driver.pump(SETTLE);
        assert!(!whole(&driver), "at {scale}: without the ring");
    }
}

/// The same of a ring round the whole table, its row out of view: the views
/// hosted along the table's edges leave it whole.
#[test]
fn hosted_views_leave_a_whole_tables_ring_whole() {
    let _serial = serial();
    if high_contrast() {
        return;
    }
    for (header, scale) in SCALES.iter().flat_map(|s| [(true, *s), (false, *s)]) {
        let mut driver = start(
            App::new().window(
                Window::new("Hosted", move || {
                    let fill = |id: &'static str| {
                        TableColumn::new(id, id, |_: &u32| {
                            Cell::view(|| Surface::new().grow().background(Rgba::rgb(20, 40, 220)))
                        })
                    };
                    Table::new(|| (0..60).collect(), |i: &u32| *i)
                        .label("Hosted")
                        .header(header)
                        .column(fill("first"))
                        .column(fill("last"))
                        .selection(signal(Some(0u32)))
                        .into()
                })
                .size(320.0, 240.0),
            ),
        );
        driver.set_system_appearance(Some(Appearance::Light));
        driver.simulate_scale(W, scale).unwrap();
        let id = nth(&driver, WidgetKind::Table, 0);
        driver.perform(id, NativeAction::Focus);
        focus_cues(&mut driver, true);
        driver.scroll_table(id, 30).unwrap();
        driver.pump(SETTLE);
        let px = |pt: f32| (pt * scale).round() as i32;
        let shot = Shot::of(&driver, id);
        let is = |x: i32, y: i32| apart(shot.at(x, y), RING) <= 26;
        let (at, clear) = (px(2.0) - 1, px(12.0));
        let edges = [
            (clear..shot.w - clear).all(|x| is(x, at)),
            (clear..shot.w - clear).all(|x| is(x, shot.h - 1 - at)),
            (clear..shot.h - clear).all(|y| is(at, y)),
            (clear..shot.h - clear).all(|y| is(shot.w - 1 - at, y)),
        ];
        assert_eq!(edges, [true; 4], "at {scale}, header {header}");
        // The views have their edges back with the ring gone.
        super::table::tests::hide_ring(&driver, id);
        driver.pump(SETTLE);
        let shot = Shot::of(&driver, id);
        let blue = (clear..shot.h - clear).filter(|y| apart(shot.at(at, *y), 0x1428DC) < 12);
        assert!(blue.count() > 20, "at {scale}, header {header}: not back");
    }
}

/// What fills a card to its edges.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Filling {
    Surface,
    Nested,
    Image,
    Table,
    Label,
}

/// W5: a rounded card with a border keeps both under whatever fills it: a
/// surface, one inside another, a picture, a table, a line of text.
#[test]
fn a_child_does_not_cover_its_cards_corners_or_border() {
    const RED: u32 = 0xC80000;
    const BLUE: Rgba = Rgba::rgb(20, 40, 220);
    let _serial = serial();
    if high_contrast() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("alu-polish-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("blue.png");
    let png = super::tests_drawing::png(8, 8, [20, 40, 220, 255]);
    std::fs::write(&file, png).unwrap();
    let source = file.to_string_lossy().into_owned();
    let blue = u32::from_be_bytes([0, BLUE.r, BLUE.g, BLUE.b]);
    for filling in [
        Filling::Surface,
        Filling::Nested,
        Filling::Image,
        Filling::Table,
        Filling::Label,
    ] {
        for scale in SCALES {
            let source = source.clone();
            let mut driver = start(
                App::new().window(
                    Window::new("Card", move || {
                        let fill = || Surface::new().background(BLUE).width(160.0).height(120.0);
                        let inside: View = match filling {
                            Filling::Surface => fill().into(),
                            Filling::Nested => Surface::new().child(fill()).into(),
                            Filling::Image => Image::new(source.clone())
                                .fit(ImageFit::Stretch)
                                .width(160.0)
                                .height(120.0)
                                .into(),
                            Filling::Table => Table::new(|| (0..2).collect(), |i: &u32| *i)
                                .label("Two")
                                .column(TableColumn::new("a", "A", |i: &u32| {
                                    Cell::text(i.to_string())
                                }))
                                .into(),
                            Filling::Label => Text::new("MMMMMMMMMMMMMMMMMMMM").into(),
                        };
                        Column::new()
                            .padding(20.0)
                            .child(
                                Surface::new()
                                    .width(160.0)
                                    .height(120.0)
                                    .corner_radius(20.0)
                                    .border_width(2.0)
                                    .border_color(Rgba::rgb(200, 0, 0))
                                    .background(Rgba::rgb(250, 250, 250))
                                    .child(inside),
                            )
                            .into()
                    })
                    .size(320.0, 240.0),
                ),
            );
            driver.set_system_appearance(Some(Appearance::Light));
            driver.simulate_scale(W, scale).unwrap();
            driver.pump(SETTLE);
            let what = format!("{filling:?} at {scale}");
            let card = nth(&driver, WidgetKind::Surface, 0);
            let shot = Shot::of(&driver, card);
            let (w, h) = (shot.w, shot.h);
            let px = |pt: f32| (pt * scale).round() as i32;
            let window = driver.window_hwnd(W).unwrap();
            let mut beside = client_in(window, None).unwrap();
            beside.right = beside.left + 4;
            beside.bottom = beside.top + 4;
            let face = Shot::at_screen(&driver, beside).at(1, 1);
            // A label is as wide as its text, not as the card.
            let sides: &[bool] = match filling {
                Filling::Label => &[false],
                _ => &[false, true],
            };
            let bottoms: &[bool] = match filling {
                Filling::Label | Filling::Table => &[false],
                _ => &[false, true],
            };
            for right in sides {
                for bottom in bottoms {
                    let at = |x: i32, y: i32| {
                        let x = if *right { w - 1 - x } else { x };
                        let y = if *bottom { h - 1 - y } else { y };
                        (shot.at(x, y), (x, y))
                    };
                    // On the diagonal: outside the arc, on the border, and
                    // for a fill inside it.
                    let (c, p) = at(px(3.0), px(3.0));
                    assert!(apart(c, face) <= 6, "{what}: {c:06x} outside, at {p:?}");
                    let on = |r: f32| ((20.0 - r * 0.5f32.sqrt()) * scale - 0.5).round() as i32;
                    let (c, p) = at(on(19.0), on(19.0));
                    assert!(
                        apart(c, RED) <= 60,
                        "{what}: {c:06x} on the border, at {p:?}"
                    );
                    if matches!(filling, Filling::Surface | Filling::Nested | Filling::Image) {
                        let (c, p) = at(on(15.5), on(15.5));
                        assert!(apart(c, blue) <= 12, "{what}: {c:06x} inside, at {p:?}");
                    }
                    // The straight edges.
                    for y in [0, px(2.0) - 1] {
                        let (c, p) = at(px(30.0), y);
                        assert!(apart(c, RED) <= 6, "{what}: {c:06x} on the edge, at {p:?}");
                    }
                }
            }
            assert!(driver.take_error().is_none());
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A card's outline that changes is followed by what fills it, though that
/// itself did not change.
#[test]
fn a_filled_card_that_becomes_rounder_repaints_what_fills_it() {
    let _serial = serial();
    if high_contrast() {
        return;
    }
    let mut driver = start(
        App::new().window(
            Window::new("Card", move || {
                Column::new()
                    .padding(20.0)
                    .child(
                        Surface::new().background(Rgba::rgb(250, 250, 250)).child(
                            Surface::new()
                                .background(Rgba::rgb(20, 40, 220))
                                .width(120.0)
                                .height(80.0),
                        ),
                    )
                    .into()
            })
            .size(240.0, 200.0),
        ),
    );
    driver.set_system_appearance(Some(Appearance::Light));
    driver.pump(SETTLE);
    let corner = |driver: &Win32TestDriver| {
        let rect = screen_rect(driver.hwnd(nth(driver, WidgetKind::Surface, 0)).unwrap());
        let window = driver.window_hwnd(W).unwrap();
        let origin = client_in(window, None).unwrap();
        let shown = super::tests_buttons::on_screen(window);
        let width = client_in(window, Some(window)).unwrap().right;
        let (x, y) = (rect.left - origin.left + 2, rect.top - origin.top + 2);
        shown[(y * width + x) as usize] & 0x00FF_FFFF
    };
    assert!(apart(corner(&driver), 0x1428DC) <= 6, "square: filled");
    let card = nth(&driver, WidgetKind::Surface, 0);
    let radius = Prop::CornerRadius(30.0);
    super::widgets::apply_prop(&driver.session().shared, card, radius);
    driver.pump(SETTLE);
    let now = corner(&driver);
    assert!(apart(now, 0x1428DC) > 60, "round: {now:06x} in the corner");
}

/// G3: a number field is never narrower than its spin buttons and a short
/// value, whatever width it is given; other fields are as narrow as asked.
#[test]
fn a_number_field_has_room_for_its_buttons_and_a_value() {
    let _serial = serial();
    for scale in SCALES {
        let value = signal(100.0);
        let mut driver = start(
            App::new().window(
                Window::new("Fields", move || {
                    Column::new()
                        .padding(20.0)
                        .gap(8.0)
                        .align(Align::Start)
                        .child(NumberInput::new(0.0, 100.0).bind(value).width(20.0))
                        .child(TextInput::new().width(20.0))
                        .into()
                })
                .size(320.0, 200.0),
            ),
        );
        driver.simulate_scale(W, scale).unwrap();
        driver.pump(SETTLE);
        let width = |kind| {
            let id = nth(&driver, kind, 0);
            driver.session().shared.state.borrow().content.widgets[&id.0]
                .frame
                .width
        };
        let number = width(WidgetKind::NumberInput);
        assert!((55.0..=72.0).contains(&number), "at {scale}: {number} wide");
        assert!((width(WidgetKind::TextInput) - 20.0).abs() < 1.0);
    }
}

/// W9: a wide shadow fades evenly, without steps.
#[test]
fn a_wide_shadow_has_no_steps() {
    let _serial = serial();
    if high_contrast() {
        return;
    }
    let mut driver = start(
        App::new().window(
            Window::new("Shadow", || {
                Column::new()
                    .padding(60.0)
                    .child(
                        Surface::new()
                            .width(160.0)
                            .height(100.0)
                            .corner_radius(8.0)
                            .background(Rgba::rgb(255, 255, 255))
                            .shadow(Shadow::new(Rgba::new(0, 0, 0, 150), 0.0, 0.0, 64.0)),
                    )
                    .into()
            })
            .size(280.0, 220.0),
        ),
    );
    driver.set_system_appearance(Some(Appearance::Light));
    driver.simulate_scale(W, 2.0).unwrap();
    driver.pump(SETTLE);
    let card = screen_rect(driver.hwnd(nth(&driver, WidgetKind::Surface, 0)).unwrap());
    let window = client_in(driver.window_hwnd(W).unwrap(), None).unwrap();
    let shot = Shot::at_screen(&driver, window);
    let light = |x: i32, y: i32| channels(shot.at(x, y))[0];
    let (left, top) = (card.left - window.left, card.top - window.top);
    // Straight out from an edge, and diagonally from a corner.
    let side: Vec<i32> = (1..60).map(|i| light(left - i, top + 100)).collect();
    let corner: Vec<i32> = (1..45).map(|i| light(left - i, top - i)).collect();
    for (what, line) in [("the side", side), ("the corner", corner)] {
        let steps: Vec<i32> = line.windows(2).map(|p| p[1] - p[0]).collect();
        let (low, high) = (steps.iter().min().unwrap(), steps.iter().max().unwrap());
        assert!(*low >= -1, "{what}: darker further out: {line:?}");
        assert!(*high <= 5, "{what}: a step of {high}: {line:?}");
        let depth = line[line.len() - 1] - line[0];
        assert!(depth > 20, "{what}: no shadow: {line:?}");
    }
}

/// Press Tab as the keyboard does: a message to the focused window, through
/// the app's loop.
fn tab(driver: &mut Win32TestDriver) {
    // SAFETY: a query, and a post to the focused window of this thread.
    unsafe {
        let focus = GetFocus();
        assert!(!focus.is_invalid(), "nothing has the focus");
        PostMessageW(Some(focus), WM_KEYDOWN, WPARAM(VK_TAB.0.into()), LPARAM(1)).unwrap();
    }
    driver.pump(SETTLE);
}

/// Tab stops on themed buttons, which are surfaces, one after the other and
/// round again, whether or not there is a native control among them; and
/// each has the whole two-tone ring. The dialog manager looks inside them
/// instead: it went to a button's label, or never came back.
#[test]
fn tab_goes_from_one_themed_button_to_the_next() {
    let _serial = serial();
    if high_contrast() {
        return;
    }
    for native in [false, true] {
        let mut driver = super::tests_drawing::start_themed(WindowAppearance::Light, move || {
            let buttons = Column::new()
                .padding(20.0)
                .gap(8.0)
                .align(Align::Start)
                .child(Button::new("First"))
                .child(Button::new("Second"));
            match native {
                true => buttons.child(TextInput::new().a11y_label("Name")).into(),
                false => buttons.into(),
            }
        });
        let shared = driver.session().shared.clone();
        let root = driver.window_hwnd(W).unwrap();
        let mut stops = with_role(&driver, AccessibilityRole::Button);
        assert_eq!(stops.len(), 2);
        if native {
            stops.push(nth(&driver, WidgetKind::TextInput, 0));
        }
        // SAFETY: a live window of this thread.
        let _ = unsafe { SetFocus(Some(root)) };
        for (i, stop) in stops.iter().cycle().take(5).enumerate() {
            tab(&mut driver);
            assert_eq!(driver.focused(), Some(*stop), "native {native}, Tab {i}");
            if i % stops.len() < 2 {
                let shot = Shot::of(&driver, *stop);
                let at = |pt: f32| shot.at(shot.w / 2, (pt * shot.scale) as i32);
                assert!(ring(at(0.0)) && ring(at(1.5)), "the ring's outer stroke");
                assert!(apart(at(2.5), RING) > 200, "its keyline: {:06x}", at(2.5));
            }
            let before = stops[(i + stops.len() - 1) % stops.len()];
            let hwnd = driver.hwnd(*stop).unwrap();
            assert_eq!(
                super::widget_keys::next_stop(&shared, root, hwnd, true),
                driver.hwnd(before),
                "native {native}, back from {i}"
            );
        }
    }
}

/// W6: a click focuses a themed button without a ring; Tab rings the same
/// button, once.
#[test]
fn a_click_leaves_no_ring_on_a_button_and_tab_draws_one() {
    let _serial = serial();
    if high_contrast() {
        return;
    }
    let mut driver = super::tests_drawing::start_themed(WindowAppearance::Light, || {
        Column::new()
            .padding(20.0)
            .align(Align::Start)
            .child(Button::new("Only"))
            .into()
    });
    let id = with_role(&driver, AccessibilityRole::Button)[0];
    let hwnd = driver.hwnd(id).unwrap();
    let ringed = |driver: &Win32TestDriver| {
        let shot = Shot::of(driver, id);
        let y = shot.h / 2;
        (0..shot.w / 4).filter(|x| ring(shot.at(*x, y))).count()
    };
    for (message, held) in [(WM_LBUTTONDOWN, 1), (WM_LBUTTONUP, 0)] {
        // SAFETY: a post to a live window of this thread, as the pointer's.
        let at = LPARAM((10 << 16) | 10);
        unsafe { PostMessageW(Some(hwnd), message, WPARAM(held), at) }.unwrap();
        driver.pump(SETTLE);
    }
    assert_eq!(driver.focused(), Some(id), "the click focuses it");
    assert_eq!(ringed(&driver), 0, "after a click");
    tab(&mut driver);
    assert_eq!(driver.focused(), Some(id), "the only stop");
    assert_eq!(ringed(&driver), 2, "after Tab");
}

/// Tab and Shift+Tab go round the topmost dialog, and nowhere behind it.
#[test]
fn tab_stays_in_the_topmost_dialog() {
    let _serial = serial();
    for (themed, bar) in [(true, false), (true, true), (false, false), (false, true)] {
        dialogs_keep_tab(themed, bar);
    }
}

/// One dialog over another, of themed buttons or native ones, in a window
/// with a toolbar or without. The page behind and the toolbar are no stops.
fn dialogs_keep_tab(themed: bool, bar: bool) {
    use aluminium_core::protocol::{Key, Modifiers};
    use aluminium_core::view::{show_modal_overlay, OverlayPlacement};
    let what = format!("themed {themed}, toolbar {bar}");
    let style = match themed {
        true => ControlStyle::Themed,
        false => ControlStyle::Native,
    };
    let page = Window::new("Dialogs", || {
        Column::new()
            .child(Button::new("Open").on_click(|| {
                for name in ["Lower", "Upper"] {
                    std::mem::forget(show_modal_overlay(OverlayPlacement::Center, move || {
                        Column::new()
                            .child(TextInput::new().a11y_label(name))
                            .child(Button::new("One"))
                            .child(Button::new("Two"))
                            .into()
                    }));
                }
            }))
            .child(TextInput::new().a11y_label("Page"))
            .into()
    })
    .size(420.0, 320.0);
    let page = match bar {
        true => page.toolbar(|| {
            let add = ToolbarItem::button("Add").on_action(|| {});
            Toolbar::new().item(add).item(ToolbarItem::search("Find"))
        }),
        false => page,
    };
    let theme =
        ThemeSource::computed(move || use_theme().with(|t| t.clone().with_control_style(style)));
    let app = App::new().theme(theme).window(page);
    let mut driver = Win32TestDriver::new(app).expect("start the Win32 backend");
    driver.pump(SETTLE);
    let buttons = |driver: &Win32TestDriver| -> Vec<WidgetId> {
        match themed {
            true => with_role(driver, AccessibilityRole::Button),
            false => {
                let kind = |id: &WidgetId| driver.snapshot(*id).map(|s| s.kind);
                let ids = driver.widgets().into_iter();
                ids.filter(|id| kind(id) == Some(WidgetKind::Button))
                    .collect()
            }
        }
    };
    let open = buttons(&driver)[0];
    driver.perform(open, NativeAction::Click);
    driver.pump(SETTLE);
    let shared = driver.session().shared.clone();
    let inside = |id: &WidgetId| !super::widget_keys::behind_modal(&shared.state.borrow(), *id);
    let mut stops = buttons(&driver);
    assert_eq!(stops.len(), 5, "{what}: the page's and two in each dialog");
    stops.retain(inside);
    let fields = (0..3).map(|n| nth(&driver, WidgetKind::TextInput, n));
    let fields: Vec<_> = fields.filter(inside).collect();
    assert_eq!(fields.len(), 1, "{what}");
    stops.insert(0, fields[0]);
    assert_eq!(
        driver.focused(),
        Some(stops[0]),
        "{what}: its first control"
    );
    assert_eq!(stops.len(), 3, "{what}");
    for (modifiers, step) in [(Modifiers::NONE, 1), (Modifiers::SHIFT, 2)] {
        let mut at = 0;
        for i in 1..=6 {
            driver.key_press(W, Key::Tab, modifiers).unwrap();
            driver.pump(SETTLE);
            at = (at + step) % 3;
            let on = driver.focused();
            assert_eq!(on, Some(stops[at]), "{what}: {modifiers:?} Tab {i}");
        }
    }
}

/// A click on a table or list that is the only stop hides its ring; Tab,
/// which leaves the focus there, shows it. Without a row too.
#[test]
fn tab_rings_the_only_stop_after_a_click_on_it() {
    let _serial = serial();
    if high_contrast() {
        return;
    }
    for count in [3, 0] {
        for kind in ROWS {
            let what = format!("{kind:?} of {count}");
            let (mut driver, id) = focused(kind, count, 1.0);
            // Any part of the ring, down its leading or its top edge, which a
            // list's row has a little in from the list's.
            let ringed = |driver: &Win32TestDriver| {
                let shot = Shot::of(driver, id);
                let down = |x: i32| (0..shot.h).filter(|y| ring(shot.at(x, *y))).count();
                let along = |y: i32| (0..shot.w).filter(|x| ring(shot.at(*x, y))).count();
                (0..6).any(|at| down(at) > 12 || along(at) > 12)
            };
            let r = screen_rect(driver.hwnd(id).unwrap());
            let at = RECT {
                top: r.bottom - 60,
                ..r
            };
            super::tests_buttons::click(&mut driver, at);
            assert_eq!(driver.focused(), Some(id), "{what}: the click");
            assert!(!ringed(&driver), "{what}: a ring after a click");
            tab(&mut driver);
            assert_eq!(driver.focused(), Some(id), "{what}: the only stop");
            assert!(ringed(&driver), "{what}: no ring after Tab");
        }
    }
}

/// W3: the thumb stays in the strip that the layout keeps clear for it,
/// however thick the ring round what it scrolls.
#[test]
fn a_thick_ring_does_not_push_the_thumb_over_the_rows() {
    let _serial = serial();
    if high_contrast() {
        return;
    }
    for kind in ROWS {
        for width in [2.0, 8.0] {
            for scale in SCALES {
                let theme = ThemeSource::computed(move || {
                    use_theme().with(|t| {
                        let mut t = t.clone();
                        t.metrics.focus_ring_width = width;
                        t.with_control_style(ControlStyle::Native)
                    })
                });
                // Not `start`, which has a theme of its own.
                let driver = Win32TestDriver::new(rows_app(kind, 60).theme(theme)).unwrap();
                let (mut driver, id) = shown(driver, kind, scale);
                // With its row out of view, the ring is round everything.
                match kind {
                    Rows::Table => driver.scroll_table(id, 30).unwrap(),
                    Rows::List(_) => {
                        let scroll = nth(&driver, WidgetKind::Scroll, 0);
                        super::frames::scroll_to(&driver.session().shared, scroll, 900);
                    }
                }
                driver.pump(SETTLE);
                let view = match kind {
                    Rows::Table => rows_window(&driver, id).0,
                    Rows::List(_) => driver.hwnd(nth(&driver, WidgetKind::Scroll, 0)).unwrap(),
                };
                heat_at(&driver, kind, id);
                let shot = Shot::at_screen(&driver, screen_rect(view));
                let reach = (0..shot.h)
                    .filter(|y| thumb_width(&shot, *y) >= (5.0 * scale) as i32)
                    .map(|y| thumb_from_right(&shot, y))
                    .max();
                let reach = reach.unwrap_or_else(|| panic!("{kind:?}, {width}: no hot thumb"));
                let room = super::overlay_scroll::room((96.0 * scale) as u32);
                assert!(
                    reach <= room,
                    "{kind:?} at {scale}, a ring of {width}: the thumb reaches {reach} of {room}"
                );
            }
        }
    }
}

/// Tab leaves a list that is the window's only stop where it is.
#[test]
fn tab_in_a_window_with_one_list_keeps_the_focus() {
    let _serial = serial();
    for kind in ROWS {
        let (mut driver, id) = focused(kind, 3, 1.0);
        tab(&mut driver);
        assert_eq!(driver.focused(), Some(id), "{kind:?}");
    }
}

/// A theme whose control height gives an indicator a broken size (20.2 points
/// in `paper`) still draws it whole: a radio button's circle and a switch's
/// knob come out the same on all sides, wherever they lie on the pixels.
#[test]
fn round_indicators_are_whole_at_a_broken_size() {
    let _serial = serial();
    if high_contrast() {
        return;
    }
    let mut kit = aluminium_core::theme::DesignKit::paper();
    for height in [30.0, 31.0, 33.0] {
        kit.control_height = height;
        let theme = kit.build();
        for scale in SCALES {
            let view = || {
                let switch = |on: bool| Switch::new().checked(move || on);
                Column::new()
                    .padding(21.0)
                    .align(Align::Start)
                    .child(RadioGroup::new(["Radio", "Other"]).selected(|| 0))
                    .child(Surface::new().height(3.0))
                    .child(switch(true))
                    .child(Surface::new().height(3.0))
                    .child(switch(false))
                    .into()
            };
            let app = App::new()
                .window(Window::new("Whole", view).size(300.0, 220.0))
                .theme(theme.clone());
            let mut driver = Win32TestDriver::new(app).unwrap();
            driver.set_system_appearance(Some(Appearance::Light));
            driver.simulate_scale(W, scale).unwrap();
            driver.pump(SETTLE);
            let mut round = 0;
            for id in driver.widgets() {
                let shape = {
                    let st = driver.session().shared.state.borrow();
                    let w = &st.content.widgets[&id.0];
                    (w.kind, w.frame.width, w.frame.height)
                };
                let (WidgetKind::Surface, across, down) = shape else {
                    continue;
                };
                if !(16.0..26.0).contains(&across) || (across - down).abs() > 1.0 {
                    continue;
                }
                round += 1;
                let shot = Shot::of(&driver, id);
                let (w, h) = (shot.w, shot.h);
                let mut worst = 0;
                for (x, y) in (0..w * h).map(|i| (i % w, i / w)) {
                    let dx = (x as f32 + 0.5) / w as f32 * 2.0 - 1.0;
                    let dy = (y as f32 + 0.5) / h as f32 * 2.0 - 1.0;
                    // The corners show what is behind it.
                    if dx.hypot(dy) > 1.0 {
                        continue;
                    }
                    let here = shot.at(x, y);
                    for there in [shot.at(w - 1 - x, y), shot.at(x, h - 1 - y)] {
                        worst = worst.max(apart(here, there));
                    }
                }
                // Smoothing alone may differ by this much of 255.
                assert!(
                    worst <= 48,
                    "{height} at {scale}: {w}x{h}, its sides differ by {worst}"
                );
            }
            assert_eq!(
                round, 4,
                "{height} at {scale}: two radio buttons, two knobs"
            );
        }
    }
}

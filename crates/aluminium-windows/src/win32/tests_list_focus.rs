//! Native tests for where a focused list's focus visual goes
//! (`list_focus.rs`): round its one selected row when all of it can be
//! seen, else round the list; never both, and never nowhere while the
//! keyboard is used.

use aluminium_core::components::content::{ListSizing, ListStyle};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    AccessibilityRole, Appearance, Key, WidgetId, WidgetKind, WindowId,
};

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    RedrawWindow, RDW_ALLCHILDREN, RDW_ERASE, RDW_INVALIDATE, RDW_UPDATENOW,
};

use super::driver::Win32TestDriver;
use super::list_focus::client_in;
use super::palette::high_contrast;
use super::tests::{nth, screen_rect, serial, start, SETTLE};
use super::tests_buttons::{click_on, on_screen, use_contrast_theme, Restore, Shot};
use super::tests_primitives::focus_cues;

const W: WindowId = WindowId(1);
const NAMES: [&str; 6] = ["Apple", "Banana", "Cherry", "Damson", "Elder", "Fig"];
/// The focus visual's outer stroke, on a light window and in the contrast
/// theme.
const LIGHT: u32 = 0x1A1A1A;
const CONTRAST: u32 = 0xFFFFFF;

/// A list of `rows` rows, `Fig` disabled, over a button.
fn list_app(style: ListStyle, sizing: ListSizing, rows: usize, picked: Signal<Vec<usize>>) -> App {
    App::new().window(
        Window::new("Lists", move || {
            Column::new()
                .padding(12.0)
                .gap(8.0)
                .child(
                    List::new(
                        move || (0..rows).collect::<Vec<_>>(),
                        |row| *row,
                        |row| {
                            let name = NAMES[row % NAMES.len()];
                            ListRow::new(format!("{name} {row}")).disabled(name == "Fig")
                        },
                    )
                    .label("Fruit")
                    .style(style)
                    .sizing(sizing)
                    .multi_selection(picked),
                )
                .child(Button::new("After"))
                .into()
        })
        .size(320.0, 360.0),
    )
}

/// The list, and its rows from the top.
fn parts(driver: &Win32TestDriver) -> (WidgetId, Vec<WidgetId>) {
    let with = |role| -> Vec<WidgetId> {
        let st = driver.session().shared.state.borrow();
        let mut found: Vec<WidgetId> = driver
            .widgets()
            .into_iter()
            .filter(|id| st.content.widgets[&id.0].a11y.role == Some(role))
            .collect();
        found.sort_by_key(|id| screen_rect(st.content.widgets[&id.0].hwnd).top);
        found
    };
    (
        with(AccessibilityRole::List)[0],
        with(AccessibilityRole::ListItem),
    )
}

/// Whether `pixel` is a focus visual's `outer` stroke.
fn is(pixel: u32, outer: u32) -> bool {
    let channel = |of: u32, shift: u32| (of >> shift) & 0xFF;
    [0, 8, 16]
        .iter()
        .all(|s| channel(pixel, *s).abs_diff(channel(outer, *s)) <= 10)
}

/// Whether all four edges of `id`, or three if the window cuts off the
/// bottom, are the focus visual's `outer` stroke: the second point of it,
/// inside a list's own border. The right one may be further in, clear of a
/// scroll bar at its widest; nothing else is on any of them.
fn ringed(driver: &Win32TestDriver, id: WidgetId, outer: u32) -> bool {
    let mut rect = screen_rect(driver.hwnd(id).unwrap());
    let window = client_in(driver.window_hwnd(W).unwrap(), None).unwrap();
    let cut = rect.bottom > window.bottom;
    rect.bottom = rect.bottom.min(window.bottom);
    let shot = Shot::at_screen(driver, rect);
    let (w, h) = (shot.w, shot.h);
    let is = |x, y| is(shot.at(x, y), outer);
    let at = (2.0 * shot.scale) as i32 - 1;
    let corner = (6.0 * shot.scale) as i32;
    let clear = super::overlay_scroll::room((96.0 * shot.scale) as u32);
    let across = || corner..w - clear - corner;
    let down = || corner..h - corner;
    let right = (w - clear - corner..w - at).any(|x| down().all(|y| is(x, y)));
    across().all(|x| is(x, at))
        && right
        && (cut || across().all(|x| is(x, h - 1 - at)))
        && down().all(|y| is(at, y))
}

/// Where the focus visual has to be.
#[derive(Clone, Copy, PartialEq, Debug)]
enum At {
    Row(usize),
    List,
    Nowhere,
}

/// The focus visual is whole, `at` and nowhere else among the list and its
/// rows that can be seen; and painting the window again adds none of it and
/// takes none away, in cut-off rows too: nothing of an earlier one is left.
#[track_caller]
fn check(what: &str, driver: &mut Win32TestDriver, at: At, outer: u32) {
    driver.pump(SETTLE);
    // First: a capture has everything painted again.
    let window = driver.window_hwnd(W).unwrap();
    let before = on_screen(window);
    // SAFETY: a live window of this thread.
    let _ = unsafe {
        RedrawWindow(
            Some(window),
            None,
            None,
            RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_UPDATENOW,
        )
    };
    let client = client_in(window, Some(window)).unwrap();
    let left: Vec<(i32, i32)> = (0i32..)
        .zip(before.iter().zip(on_screen(window)))
        .filter(|(_, (was, now))| is(**was, outer) != is(*now, outer))
        .map(|(i, _)| (i % client.right, i / client.right))
        .collect();
    let first = left.first();
    let count = left.len();
    assert!(
        left.is_empty(),
        "{what}: something is left behind, {count} pixels from {first:?} to {:?}",
        left.last()
    );
    let (list, rows) = parts(driver);
    let ringed = |id| ringed(driver, id, outer);
    assert_eq!(ringed(list), at == At::List, "{what}: round the list");
    let mut outside = screen_rect(driver.hwnd(list).unwrap());
    outside.bottom = outside.bottom.min(client_in(window, None).unwrap().bottom);
    for (i, row) in rows.iter().enumerate() {
        let rect = screen_rect(driver.hwnd(*row).unwrap());
        if rect.top >= outside.top && rect.bottom <= outside.bottom {
            assert_eq!(ringed(*row), at == At::Row(i), "{what}: round row {i}");
        } else {
            assert_ne!(at, At::Row(i), "{what}: the row is cut off");
        }
    }
}

fn focus(driver: &mut Win32TestDriver) {
    let (list, _) = parts(driver);
    driver.perform(list, NativeAction::Focus);
    driver.pump(SETTLE);
    assert_eq!(driver.focused(), Some(list));
}

/// The app changes the selection itself; it is applied with the next event,
/// here of a key that nothing takes.
fn pick(driver: &mut Win32TestDriver, picked: Signal<Vec<usize>>, rows: Vec<usize>) {
    picked.set(rows);
    press(driver, Key::F(9), Modifiers::NONE);
}

fn press(driver: &mut Win32TestDriver, key: Key, modifiers: Modifiers) {
    driver.key_press(W, key, modifiers).unwrap();
}

/// It follows the selection from row to row, shows for the keyboard only,
/// and leaves with the focus: in a sidebar and in a plain list, at 100, 150
/// and 200%.
#[test]
fn a_lists_focus_visual_is_round_its_selected_row() {
    let _serial = serial();
    if high_contrast() {
        return;
    }
    for style in [ListStyle::Sidebar, ListStyle::Plain] {
        for scale in [1.0, 1.5, 2.0] {
            let picked = signal(Vec::new());
            let mut driver = start(list_app(style, ListSizing::FitContent, 5, picked));
            driver.set_system_appearance(Some(Appearance::Light));
            driver.simulate_scale(W, scale).unwrap();
            let check = |what: &str, driver: &mut Win32TestDriver, at| {
                check(&format!("{style:?} at {scale}, {what}"), driver, at, LIGHT)
            };
            focus(&mut driver);
            focus_cues(&mut driver, true);
            check("nothing selected", &mut driver, At::List);
            for row in 0..3 {
                press(&mut driver, Key::ArrowDown, Modifiers::NONE);
                check("moved down", &mut driver, At::Row(row));
            }
            press(&mut driver, Key::ArrowUp, Modifiers::NONE);
            check("moved up", &mut driver, At::Row(1));
            let row = parts(&driver).1[3];
            click_on(&mut driver, row);
            assert_eq!(picked.get(), [3]);
            check("clicked", &mut driver, At::Nowhere);
            press(&mut driver, Key::Home, Modifiers::NONE);
            check("the keyboard again", &mut driver, At::Row(0));
            press(&mut driver, Key::Tab, Modifiers::NONE);
            check("the focus elsewhere", &mut driver, At::Nowhere);
        }
    }
}

/// With several rows selected nothing says which the keyboard moves from,
/// and a disabled one is not one it moves from: the list keeps it.
#[test]
fn a_list_without_one_selected_row_keeps_its_focus_visual() {
    let _serial = serial();
    if high_contrast() {
        return;
    }
    let picked = signal(vec![1]);
    let mut driver = start(list_app(
        ListStyle::Plain,
        ListSizing::FitContent,
        6,
        picked,
    ));
    driver.set_system_appearance(Some(Appearance::Light));
    focus(&mut driver);
    focus_cues(&mut driver, true);
    check("one selected", &mut driver, At::Row(1), LIGHT);
    press(&mut driver, Key::ArrowDown, Modifiers::SHIFT);
    assert_eq!(picked.get(), [1, 2]);
    check("two selected", &mut driver, At::List, LIGHT);
    press(&mut driver, Key::ArrowDown, Modifiers::NONE);
    assert_eq!(picked.get(), [3]);
    check("one again", &mut driver, At::Row(3), LIGHT);
    // The app's own changes, with no key.
    pick(&mut driver, picked, vec![5]);
    check("a disabled row", &mut driver, At::List, LIGHT);
    pick(&mut driver, picked, vec![5, 0]);
    check("and an enabled one", &mut driver, At::Row(0), LIGHT);
    pick(&mut driver, picked, Vec::new());
    check("none", &mut driver, At::List, LIGHT);
}

/// A selected row that is cut off, or out of view, leaves it to the list,
/// and has it again once all of it can be seen: by scrolling and by the
/// window's size.
#[test]
fn a_row_scrolled_or_cut_off_leaves_the_focus_visual_to_its_list() {
    let _serial = serial();
    if high_contrast() {
        return;
    }
    let picked = signal(vec![1]);
    let mut driver = start(list_app(ListStyle::Plain, ListSizing::Fill, 40, picked));
    driver.set_system_appearance(Some(Appearance::Light));
    focus(&mut driver);
    focus_cues(&mut driver, true);
    check("in view", &mut driver, At::Row(1), LIGHT);
    let scroll = nth(&driver, WidgetKind::Scroll, 0);
    let (list, rows) = parts(&driver);
    let row = screen_rect(driver.hwnd(rows[1]).unwrap());
    let top = screen_rect(driver.hwnd(list).unwrap()).top;
    let (above, height) = (row.top - top, row.bottom - row.top);
    for (what, to, at) in [
        ("scrolled, still whole", above / 2, At::Row(1)),
        ("half of it above", above + height / 2, At::List),
        ("out of view", above + height * 7 / 2, At::List),
        ("half of it again", above + height / 2, At::List),
        ("scrolled back", 0, At::Row(1)),
    ] {
        super::frames::scroll_to(&driver.session().shared, scroll, to);
        check(what, &mut driver, at, LIGHT);
    }
    pick(&mut driver, picked, vec![1, 2]);
    check("two selected", &mut driver, At::List, LIGHT);
    pick(&mut driver, picked, Vec::new());
    check("none selected", &mut driver, At::List, LIGHT);
    // Keys bring the row they move to into view, whole.
    for (key, at) in [(Key::End, At::Row(39)), (Key::Home, At::Row(0))] {
        // Row 39 is `Damson`; the disabled ones are passed over.
        press(&mut driver, key, Modifiers::NONE);
        check("a key", &mut driver, at, LIGHT);
    }
    let edge = driver.hwnd(list).unwrap();
    shrink_and_grow(&mut driver, picked, edge);
    // A list as high as its rows stays so: only the window cuts it.
    let mut driver = start(list_app(
        ListStyle::Plain,
        ListSizing::FitContent,
        6,
        picked,
    ));
    driver.set_system_appearance(Some(Appearance::Light));
    focus(&mut driver);
    focus_cues(&mut driver, true);
    let edge = driver.window_hwnd(W).unwrap();
    shrink_and_grow(&mut driver, picked, edge);
}

/// The window shrinks until its bottom, or the list's, `edge`'s, cuts row 4,
/// the selected one, in half; and grows again.
#[track_caller]
fn shrink_and_grow(driver: &mut Win32TestDriver, picked: Signal<Vec<usize>>, edge: HWND) {
    pick(driver, picked, vec![4]);
    check("before the window shrinks", driver, At::Row(4), LIGHT);
    let row = screen_rect(driver.hwnd(parts(driver).1[4]).unwrap());
    let by = screen_rect(edge).bottom - (row.top + row.bottom) / 2;
    let height = 360.0 - by as f32 / driver.window_scale(W);
    driver.resize_window(W, 320.0, height).unwrap();
    check("cut off by the window", driver, At::List, LIGHT);
    driver.resize_window(W, 320.0, 360.0).unwrap();
    check("whole again", driver, At::Row(4), LIGHT);
    driver.resize_window(W, 360.0, 360.0).unwrap();
    check("wider", driver, At::Row(4), LIGHT);
}

/// Under a contrast theme a selected row looks the same with the focus and
/// without it: the focus visual is what tells them apart.
#[test]
fn a_contrast_theme_shows_the_focus_visual_on_the_selected_row() {
    let _serial = serial();
    let _restore = Restore;
    for style in [ListStyle::Sidebar, ListStyle::Plain] {
        let picked = signal(vec![1]);
        let mut driver = start(list_app(style, ListSizing::FitContent, 5, picked));
        use_contrast_theme(&mut driver);
        focus(&mut driver);
        focus_cues(&mut driver, true);
        check("focused", &mut driver, At::Row(1), CONTRAST);
        press(&mut driver, Key::ArrowDown, Modifiers::NONE);
        check("moved", &mut driver, At::Row(2), CONTRAST);
        press(&mut driver, Key::ArrowDown, Modifiers::SHIFT);
        check("two selected", &mut driver, At::List, CONTRAST);
        press(&mut driver, Key::Tab, Modifiers::NONE);
        check("the focus elsewhere", &mut driver, At::Nowhere, CONTRAST);
    }
}

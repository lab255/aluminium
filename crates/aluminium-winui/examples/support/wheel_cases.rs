//! The wheel while a menu is open, for `content_probe`: `menu-wheel`. It turns
//! nothing then, and the same as before once the menu is closed. And beside a split
//! view's divider: `split-wheel`, with what a screen reader is told of it.
//! No page is in the window: the wheel turns one under a menu too.

use std::sync::atomic::{AtomicBool, AtomicU8};

use aluminium::prelude::{CellGrid, CellGridHandle, CellGridSender, LogHandle};
use aluminium_core::components::content::{Cell, Table, TableColumn, TableColumnWidth};
use windows::core::w;
use windows::Win32::UI::Accessibility::UIA_RangeValueValuePropertyId;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_LEFT;
use windows::Win32::UI::WindowsAndMessaging::{SetWindowPos, SWP_NOMOVE, SWP_NOZORDER};

use super::menu_cases::{in_strip, is_open};
use super::surface_cases::beat;
use super::table_cases::rows;
use super::*;

/// Whether the app has its controls disabled.
static OFF: AtomicBool = AtomicBool::new(false);

/// The app's theme: the system's, its own with controls of WinUI's, or with drawn ones.
static LOOK: AtomicU8 = AtomicU8::new(0);

static GRID: Mutex<Option<CellGridSender>> = Mutex::new(None);

/// What the wheel turns, by which way it can go at first, and how that shows: in a
/// picture, or by what the app is told with the focus in it.
const ALL: [(&str, i32, bool); 9] = [
    ("scroll", 1, true),
    ("area", 1, true),
    ("log", -2, true),
    ("cells", -2, true),
    ("rows", 2, true),
    ("filled", 2, true),
    ("days", 1, true),
    ("number", -1, false),
    ("drop", 1, false),
];

fn boxed(id: &'static str, high: f32, view: impl Into<View>) -> Surface {
    Surface::new().height(high).child(view).test_id(id)
}

/// A table with a button under the pointer, wherever it is scrolled to.
fn filled() -> impl Into<View> {
    let cell = |n: &u32| {
        let name = format!("Do {n}");
        Cell::view(move || Button::new(name.clone()).control_style(ControlStyle::Native))
    };
    let column = TableColumn::new("act", "Act", cell);
    Table::new(|| (0..100).collect(), |n: &u32| *n)
        .column(column.width(TableColumnWidth::Fixed(180.0.into())))
}

fn view(log: &LogHandle, grid: &CellGridHandle) -> View {
    let native = ControlStyle::Native;
    let (number, chosen) = (signal(5.0), signal(1));
    let day = signal(Date::new(2026, 5, 15).unwrap());
    let on = signal(true);
    interval(10, move || {
        if on.get() == OFF.load(Ordering::SeqCst) {
            on.set(!on.get());
            say(format!("enabled {}", on.get()));
        }
    })
    .detach();
    let look = signal(0);
    interval(10, move || {
        let now = LOOK.load(Ordering::SeqCst);
        if look.get() != now {
            look.set(now);
            say(format!("look {now}"));
        }
    })
    .detach();
    let theme = ThemeSource::computed(move || match look.get() {
        0 => Theme::system(),
        1 => Theme::macos().with_control_style(ControlStyle::Native),
        _ => Theme::macos().with_control_style(ControlStyle::Themed),
    });
    let text = (0..60).map(|n| format!("line {n}\n")).collect::<String>();
    let text = signal(text);
    let band = |n: u8| {
        let color = Rgba::rgb(n * 20, 255 - n * 20, n * 7);
        Surface::new().height(30.0).background(color)
    };
    let tall = (0..12).fold(Column::new(), |all, n| all.child(band(n)));
    let left = Column::new()
        .gap(10.0)
        .width(200.0)
        // Under the menu.
        .child(Surface::new().height(120.0))
        .child(boxed("scroll", 90.0, Scroll::new(tall)))
        .child(
            NumberInput::new(0.0, 10.0)
                .control_style(native)
                .value(move || number.get())
                .on_change(move |to| {
                    say(format!("number {to}"));
                    number.set(to);
                })
                .test_id("number"),
        )
        .child(
            Select::new(["One", "Two", "Three", "Four"])
                .selected(move || chosen.get())
                .enabled(move || on.get())
                .on_select(move |to| {
                    say(format!("drop {to}"));
                    chosen.set(to);
                })
                .test_id("drop"),
        )
        .child(boxed("filled", 130.0, filled()));
    let middle = Column::new()
        .gap(10.0)
        .width(260.0)
        .child(
            TextArea::new()
                .enabled(move || on.get())
                .bind(text)
                .height(100.0)
                .test_id("area"),
        )
        .child(boxed("log", 100.0, LogView::new(log)))
        .child(boxed("cells", 100.0, CellGrid::new(grid)))
        .child(boxed("rows", 130.0, rows()));
    let calendar = DatePicker::new(day)
        .control_style(native)
        .style(DatePickerStyle::Calendar);
    let all = Row::new()
        .padding(20.0)
        .gap(20.0)
        .child(left)
        .child(middle)
        .child(boxed("days", 352.0, calendar).width(300.0));
    ThemeScope::new(theme, all).into()
}

/// A picture of the left part of `id`, without its bar, once it stands.
fn picture(d: &Driver, id: &str) -> Vec<u8> {
    let (r, inset) = (d.rect(id), (4.0 * d.scale()) as i32);
    let at = POINT {
        x: r.left + inset,
        y: r.top + inset,
    };
    let take = || {
        let (w, h) = ((r.right - r.left) * 3 / 4, r.bottom - r.top - 2 * inset);
        desk::read_screen(at, w, h).unwrap()
    };
    let mut last = take();
    let stands = wait(|| {
        beat();
        let now = take();
        let same = now == last;
        last = now;
        same
    });
    check(&format!("{id}: it stands"), stands, ());
    last
}

fn cases(d: &Driver) {
    let grid = GRID.lock().unwrap().clone().unwrap();
    for n in 0..60 {
        grid.update(|frame| {
            let rows = frame.size().rows;
            frame.scroll(0..rows, 1);
            let style = aluminium::prelude::CellStyle::new();
            frame.put(rows - 1, 0, &format!("line {n}"), style);
        });
    }
    d.settle();
    turns(d, "", &ALL);
    // What the controls are made of can be another thing now.
    let some = [ALL[0], ALL[1], ALL[8]];
    for on in [true, false] {
        let set = desk::high_contrast(on);
        check(&format!("contrast {on}"), set.is_ok(), set);
        std::thread::sleep(Duration::from_millis(1500));
        d.settle();
        turns(d, &format!("contrast {on}, "), &some);
    }
    for off in [true, false] {
        OFF.store(off, Ordering::SeqCst);
        let line = format!("enabled {}", !off);
        let done = wait(|| d.since(0).last() == Some(&line));
        check(&line, done, ());
        d.settle();
    }
    turns(d, "enabled again, ", &some);
    let look = |now: u8| {
        LOOK.store(now, Ordering::SeqCst);
        let line = format!("look {now}");
        let done = wait(|| d.since(0).last() == Some(&line));
        check(&line, done, ());
        d.settle();
    };
    look(1);
    turns(d, "another theme, ", &some);
    look(2);
    look(0);
    turns(d, "drawn and native again, ", &some);
}

fn turns(d: &Driver, when: &str, all: &[(&str, i32, bool)]) {
    let bar = in_strip(d, w!("AluminiumMenuBar"), 20);
    for &(id, way, shows) in all {
        let r = d.rect(id);
        let over = POINT {
            x: (r.left + r.right) / 2,
            y: (r.top + r.bottom) / 2,
        };
        // What the wheel does to it: whether the picture is another one, and what
        // the app hears.
        let turn = |way: i32| {
            desk::move_to(over);
            beat();
            let (before, at) = (shows.then(|| picture(d, id)), d.mark());
            desk::wheel(over, way);
            beat();
            beat();
            d.settle();
            let now = shows.then(|| picture(d, id));
            (before != now, d.since(at))
        };
        if !shows {
            // SAFETY: a UI Automation client.
            let moved = unsafe { d.element(id).SetFocus() };
            check(
                &format!("{when}{id}: it gets the keyboard"),
                moved.is_ok(),
                moved,
            );
            d.settle();
        }
        let turned = |(other, said): &(bool, Vec<String>)| match shows {
            true => *other,
            false => said.iter().any(|line| line.starts_with(id)),
        };
        let free = turn(way);
        check(
            &format!("{when}{id}: the wheel turns it"),
            turned(&free),
            free,
        );

        desk::click(bar);
        check(&format!("{when}{id}: a menu is open"), wait(is_open), ());
        for way in [way, -way] {
            let under = turn(way);
            let still = !under.0 && under.1.iter().all(|line| line.starts_with("hover"));
            let what = format!("{when}{id}: not under the menu, {way}");
            check(&what, still, under);
        }
        check(&format!("{when}{id}: the menu stays"), is_open(), ());
        d.key(VK_ESCAPE);
        d.key(VK_ESCAPE);
        check(
            &format!("{when}{id}: it is closed"),
            wait(|| !is_open()),
            (),
        );

        let again = turn(-way);
        check(
            &format!("{when}{id}: and turns it then"),
            turned(&again),
            again,
        );
    }
}

fn menus() -> MenuBar {
    let items = Menu::new("File").item(MenuItem::new("New", || say("menu New")));
    MenuBar::new().menu(items)
}

pub fn wheel() {
    let (log, grid) = (LogHandle::new(), CellGridHandle::new());
    for n in 0..200 {
        log.append(format!("line {n}\n"));
    }
    *GRID.lock().unwrap() = Some(grid.sender());
    let ui = move || view(&log, &grid);
    let window = Window::new("Content", ui).size(880.0, 560.0);
    let backend = WinUiBackend::new();
    let done = run(App::new().menu_bar(menus).window(window), backend, cases);
    check("the app ends well", done.is_ok(), done);
}

/// A view beside the divider of a split view loses three points to it: the wheel
/// turns it everywhere else. And who hears of its value.
pub fn beside_a_divider() {
    let ui = || {
        let rows = (0..60).fold(Column::new(), |column, n| {
            column.child(Text::new(format!("row {n}")).test_id(format!("row {n}")))
        });
        SplitView::new()
            .pane(
                Pane::new(Scroll::new(rows).test_id("view"))
                    .size(200.0)
                    .limits(100.0, 400.0),
            )
            .pane(Pane::new(Button::new("Other").test_id("other")).limits(350.0, 900.0))
            .test_id("split")
            .into()
    };
    let window = Window::new("Content", ui).size(600.0, 300.0);
    let done = run(App::new().window(window), WinUiBackend::new(), |d| {
        let view = d.rect("view");
        let y = (view.top + view.bottom) / 2;
        let line = view.right;
        for (left, turns) in [(-2.0, false), (1.5, false), (5.0, true), (100.0, true)] {
            let before = d.rect("row 14").top;
            let x = line - (left * d.scale()) as i32;
            desk::wheel(POINT { x, y }, 1);
            let moved = || d.rect("row 14").top != before;
            let ok = match turns {
                true => wait(moved),
                false => {
                    d.is_still("row 14");
                    !moved()
                }
            };
            check(&format!("the wheel {left} points before the line"), ok, ());
            d.settle();
        }

        // Assistive technology hears of the value while the divider has the focus,
        // and once for a drag.
        let mut client = super::state_cases::listener(d.hwnd);
        let line = format!("split-divider-0 {}", UIA_RangeValueValuePropertyId.0);
        let told = |what: &str, count| {
            let told = wait(|| super::state_cases::heard(&line) >= count);
            // One too many would be there by then.
            std::thread::sleep(Duration::from_millis(200));
            let heard = super::state_cases::heard(&line);
            check(what, told && heard == count, heard);
        };
        let moved = |what: &str, act: &dyn Fn()| {
            let before = d.rect("view").right;
            act();
            check(what, wait(|| d.rect("view").right != before), ());
            d.settle();
        };
        d.focus("other");
        let elsewhere = wait(|| d.focused() == "other");
        check("the focus is elsewhere", elsewhere, ());
        for (what, by) in [("a narrower window", -200), ("a wider one", 200)] {
            moved(what, &|| {
                let mut r = RECT::default();
                // SAFETY: plain calls on a live window.
                let done = unsafe {
                    let _ = GetWindowRect(d.hwnd, &mut r);
                    let (w, h) = (r.right - r.left + by, r.bottom - r.top);
                    SetWindowPos(d.hwnd, None, 0, 0, w, h, SWP_NOMOVE | SWP_NOZORDER)
                };
                check("is sized", done.is_ok(), done);
            });
        }
        told("it is not told", 0);
        check("the focus is where it was", d.focused() == "other", ());
        d.focus("split-divider-0");
        moved("an arrow key", &|| desk::key_with(VK_LEFT, None));
        told("one for the key", 1);
        moved("a drag", &|| {
            let x = d.rect("view").right;
            desk::press(POINT { x, y });
            for by in 1..=5 {
                desk::move_to(POINT { x: x + by * 8, y });
                d.settle();
            }
            desk::release();
        });
        told("one for the drag", 2);
        moved("another key", &|| desk::key_with(VK_LEFT, None));
        told("one for the key", 3);
        drop(client.stdin.take());
        let done = client.wait();
        check("the listener ends", done.is_ok(), done);
    });
    check("the app ends well", done.is_ok(), done);
}

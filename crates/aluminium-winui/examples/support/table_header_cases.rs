//! `content_probe table-header…` and `table-sideways`: the header of a native table, by
//! the pointer, a finger and the keyboard, and the columns that are wider than the
//! view. `table-header` is there with `-plain` too, the same with the controls of
//! Windows, whose answers count. What they do not have is in `table-header-more`.

use std::sync::atomic::AtomicBool;

use aluminium_core::components::content::{
    BuildRows, Cell, SortOrder, Table, TableColumn, TableLayout,
};
use aluminium_core::theme::Theme;
use aluminium_windows::WindowsBackend;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_LEFT, VK_RIGHT, VK_UP};
use windows::Win32::UI::Input::Pointer::*;

use super::press_cases::fingers;
use super::table_cases::around;
use super::table_input_cases::APART;
use super::*;

/// The widths and the order that the app keeps for the user.
static KEPT: Mutex<Option<TableLayout>> = Mutex::new(None);

/// The columns as they begin: Name, Size and Kind, of which the last does not sort.
const WIDE: [f32; 3] = [120.0, 100.0, 90.0];
const TOO_WIDE: [f32; 3] = [200.0, 100.0, 90.0];

/// As if the user had made them so wide before. One with a fixed width stays as it is.
fn kept_from(wide: [f32; 3]) -> TableLayout {
    let mut layout = TableLayout::default();
    let names = ["name", "size", "kind"].map(String::from);
    layout.widths = names.into_iter().zip(wide).collect();
    layout
}

fn view(wide: [f32; 3]) -> View {
    let (sort, layout) = (signal(None::<SortOrder>), signal(kept_from(wide)));
    let chosen = signal(Vec::new());
    effect(move || {
        if let Some(order) = sort.get() {
            say(format!("by {} {:?}", order.column, order.direction));
        }
    });
    effect(move || {
        let now = layout.get();
        let before = KEPT.lock().unwrap().replace(now.clone());
        if before.is_some_and(|before| before.order != now.order) {
            say(format!("order {}", now.order.join(" ")));
        }
    });
    effect(move || {
        let now: Vec<u32> = chosen.get();
        if !now.is_empty() {
            say(format!("chosen {now:?}"));
        }
    });
    let name = TableColumn::new("name", "Name", |n: &u32| Cell::text(format!("Row {n}")));
    let size = TableColumn::new("size", "Size", |n: &u32| {
        Cell::number(format!("{} kB", n * 7))
    });
    let kind = TableColumn::new("kind", "Kind", |_: &u32| Cell::text("a file"));
    let table = Table::new(|| (0..100).collect(), |n: &u32| *n)
        .label("Rows")
        .build_rows(BuildRows::Visible)
        .column(name.sort_by(u32::cmp))
        .column(size.sort_by(u32::cmp))
        .column(kind)
        .sort(sort)
        .layout(layout)
        .reorderable_columns(true)
        .multi_selection(chosen);
    let ask = || {
        let no = AlertButton::new("No").role(ButtonRole::Default);
        show_alert(AlertOptions::new("Sure?").button(no), |_| say("answered"));
    };
    ask_when_told(ask);
    around(table)
}

pub(super) static ASK: AtomicBool = AtomicBool::new(false);

pub(super) fn ask_when_told(ask: impl Fn() + 'static) {
    interval(5, move || {
        if ASK.swap(false, Ordering::SeqCst) {
            ask();
        }
    })
    .detach();
}

fn app(wide: [f32; 3], width: f32) -> App {
    *KEPT.lock().unwrap() = None;
    App::new().window(Window::new("Content", move || view(wide)).size(width, 420.0))
}

fn with_winui(app: App, drive: fn(&Driver)) {
    let done = run(app, WinUiBackend::new(), drive);
    check("the app ends well", done.is_ok(), done);
}

/// How wide the user made column `id`.
fn width_of(id: &str) -> Option<f32> {
    let kept = KEPT.lock().unwrap();
    let widths = &kept.as_ref()?.widths;
    widths.iter().find(|(column, _)| column == id).map(|c| c.1)
}

impl Driver {
    /// A place in the header, `x` points from the table's edge.
    fn on_head(&self, x: f32) -> POINT {
        let (top, scale) = (self.rect("top"), self.scale());
        POINT {
            x: top.left + (f64::from(x) * scale).round() as i32,
            y: top.bottom + (24.0 * scale) as i32,
        }
    }

    fn drag_head(&self, from: f32, to: f32) {
        desk::press(self.on_head(from));
        for step in 1..=5 {
            desk::move_to(self.on_head(from + (to - from) * step as f32 / 5.0));
            std::thread::sleep(Duration::from_millis(20));
        }
        desk::release();
        self.settle();
    }

    fn on_it(&self, what: &str, act: impl Fn(), lines: &[&str]) {
        std::thread::sleep(APART);
        let at = self.mark();
        act();
        self.rows_told(what, at, lines);
    }

    fn column_is(&self, what: &str, id: &str, wide: f32) {
        let good = wait(|| width_of(id).is_some_and(|now| (now - wide).abs() < 1.1));
        check(what, good, (width_of(id), wide));
    }

    /// How far the text `name` begins from the table's edge, in points.
    fn text_at(&self, name: &str) -> f64 {
        let all = self.texts_of_table();
        let text = all.iter().find(|text| text.text == name);
        text.map_or(f64::MIN, |text| text.left)
    }
}

fn presses(d: &Driver) {
    assert!(wait(|| d.text_rect("Row 0").is_some()), "no row");
    let on = |x: f32| move || desk::click(d.on_head(x));
    d.on_it("a title", on(40.0), &["by name Ascending"]);
    d.on_it("once more", on(40.0), &["by name Descending"]);
    let turned = || Some(d.text_rect("Row 1")?.top < d.text_rect("Row 0")?.top);
    d.until("and the rows are", || turned() == Some(true));
    d.on_it("another", on(170.0), &["by size Ascending"]);
    d.on_it("one that does not sort", on(260.0), &[]);
    d.on_it("beside them", on(345.0), &[]);
    d.on_it(
        "let go over the rows",
        || {
            desk::press(d.on_head(40.0));
            let mut below = d.on_head(40.0);
            below.y += (60.0 * d.scale()) as i32;
            desk::move_to(below);
            desk::release();
        },
        &[],
    );

    // The edge between two, from both sides of it.
    std::thread::sleep(APART);
    let at = d.mark();
    d.drag_head(118.0, 148.0);
    d.column_is("an edge", "name", 150.0);
    d.drag_head(152.0, 92.0);
    d.column_is("and back from the other side", "name", 90.0);
    desk::press(d.on_head(90.0));
    desk::move_to(d.on_head(130.0));
    d.column_is("before it is let go", "name", 130.0);
    desk::move_to(d.on_head(120.0));
    d.column_is("too", "name", 120.0);
    desk::release();
    d.rows_told("which sorts nothing", at, &[]);

    // A dialog ends both.
    d.on_it(
        "a title, and a dialog",
        || {
            desk::press(d.on_head(40.0));
            ASK.store(true, Ordering::SeqCst);
            d.until("it asks", || window("Sure?").is_some());
            desk::release();
            d.settle();
            d.answer_in("Sure?", "No");
        },
        &["answered"],
    );
    d.on_it(
        "an edge, and a dialog",
        || {
            desk::press(d.on_head(120.0));
            ASK.store(true, Ordering::SeqCst);
            d.until("it asks", || window("Sure?").is_some());
            desk::move_to(d.on_head(160.0));
            desk::release();
            d.settle();
            d.answer_in("Sure?", "No");
        },
        &["answered"],
    );
    d.column_is("it is as it was", "name", 120.0);
    d.on_it("and after it", on(40.0), &["by name Ascending"]);
}

pub fn header() {
    with_winui(app(WIDE, 420.0), presses);
}

pub fn header_plain() {
    let done = run_by(app(WIDE, 420.0), WindowsBackend::new(), presses);
    check("the app ends well", done.is_ok(), done);
}

pub fn more() {
    with_winui(app(WIDE, 420.0), |d| {
        assert!(wait(|| d.text_rect("Row 0").is_some()), "no row");
        let drag = |from: f32, to: f32| move || d.drag_head(from, to);
        d.on_it(
            "a title to the right",
            drag(30.0, 180.0),
            &["order size name kind"],
        );
        let at = d.text_at("Row 0");
        check("its cells too", (100.0..130.0).contains(&at), at);
        d.on_it("not as far as another", drag(30.0, 60.0), &[]);
        d.on_it("to the end", drag(30.0, 340.0), &["order name kind size"]);
        d.on_it(
            "and to the start",
            drag(260.0, 5.0),
            &["order size name kind"],
        );
        d.on_it(
            "and where it was",
            drag(30.0, 180.0),
            &["order name size kind"],
        );
        d.on_it(
            "a title, and a dialog",
            || {
                desk::press(d.on_head(30.0));
                desk::move_to(d.on_head(180.0));
                ASK.store(true, Ordering::SeqCst);
                d.until("it asks", || window("Sure?").is_some());
                desk::release();
                d.settle();
                d.answer_in("Sure?", "No");
            },
            &["answered"],
        );

        let twice = || {
            desk::click(d.on_head(120.0));
            desk::click(d.on_head(120.0));
        };
        d.on_it("two clicks on an edge", twice, &[]);
        let wide = width_of("name").unwrap_or_default();
        check("as wide as it needs", (50.0..110.0).contains(&wide), wide);

        // SAFETY: input on a test machine.
        let ready = unsafe { InitializeTouchInjection(1, TOUCH_FEEDBACK_NONE) };
        check("a finger", ready.is_ok(), ready);
        let touch = |from: f32, to: f32| {
            let down = POINTER_FLAG_DOWN | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
            let stay = POINTER_FLAG_UPDATE | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
            let _ = fingers(&[(0, d.on_head(from), down)]);
            for step in 1..=4 {
                let x = from + (to - from) * step as f32 / 4.0;
                let _ = fingers(&[(0, d.on_head(x), stay)]);
            }
            let _ = fingers(&[(0, d.on_head(to), POINTER_FLAG_UP)]);
        };
        d.on_it("a tap", || touch(30.0, 30.0), &["by name Ascending"]);
        d.on_it("a finger pulls an edge", || touch(wide, wide + 40.0), &[]);
        d.column_is("so far", "name", wide + 40.0);
    });
}

pub fn keys() {
    with_winui(app(TOO_WIDE, 300.0), |d| {
        d.focus("top");
        let key = |key| move || desk::key_with(key, None);
        let back = || desk::key_with(VK_TAB, Some(VK_SHIFT));
        d.on_it("Tab to the header", key(VK_TAB), &[]);
        d.on_it("Space", key(VK_SPACE), &["by name Ascending"]);
        d.on_it("Return", key(VK_RETURN), &["by name Descending"]);
        d.on_it("to the right", key(VK_RIGHT), &[]);
        d.on_it("the next", key(VK_SPACE), &["by size Ascending"]);
        d.on_it(
            "the last, which does not sort",
            || {
                key(VK_RIGHT)();
                key(VK_RIGHT)();
                key(VK_SPACE)();
            },
            &[],
        );
        let r = d.text_rect("Kind").unwrap_or_default();
        let view = d.rect("top").left + (260.0 * d.scale()) as i32;
        check(
            "it shows",
            r.right <= view && r.right > r.left,
            (r.right, view),
        );
        d.on_it(
            "and back",
            || {
                key(VK_LEFT)();
                key(VK_LEFT)();
                key(VK_LEFT)();
                key(VK_SPACE)();
            },
            &["by name Ascending"],
        );
        d.until("which shows too", || d.text_at("Name") > 0.0);
        d.on_it(
            "Tab to the rows",
            || {
                key(VK_TAB)();
                key(VK_DOWN)();
            },
            &["chosen [0]"],
        );
        d.on_it(
            "back to the sorted one",
            || {
                back();
                key(VK_SPACE)();
            },
            &["by name Descending"],
        );
        back();
        d.until("and out", || d.focused() == "top");
        d.key(VK_TAB);
        d.key(VK_TAB);
        d.key(VK_TAB);
        d.until("out on the other side", || d.focused() == "last");
        d.on_it(
            "back into the rows",
            || {
                back();
                key(VK_UP)();
            },
            &["chosen [1]"],
        );
        d.on_it(
            "a click is for the rows",
            || {
                back();
                desk::click(d.on_head(40.0));
                d.settle();
                key(VK_DOWN)();
            },
            &["by name Ascending", "chosen [2]"],
        );
    });
}

pub fn sideways() {
    with_winui(app(TOO_WIDE, 300.0), |d| {
        assert!(wait(|| d.text_rect("Row 0").is_some()), "no row");
        // These two are never cut at the left edge, where nobody would say so.
        let begin = (d.text_at("Size"), d.text_at("7 kB"));
        let moved = |what: &str, good: &dyn Fn(f64) -> bool| {
            let by = || begin.0 - d.text_at("Size");
            check(what, wait(|| good(by())), by());
            d.settle();
            // It slides to its place: only what was read while it stood is compared.
            let (mut head, mut cell) = (by(), f64::NAN);
            wait(|| {
                let before = std::mem::replace(&mut head, f64::NAN);
                cell = begin.1 - d.text_at("7 kB");
                head = by();
                head == before
            });
            check(
                "the header with the rows",
                (head - cell).abs() < 1.1,
                (head, cell),
            );
        };
        // Columns of 390 in a view of 260.
        let (start, end) = (|by: f64| by.abs() < 1.1, |by: f64| (by - 130.0).abs() < 1.6);
        let over = {
            let r = d.text_rect("Row 3").unwrap();
            POINT {
                x: r.left + 10,
                y: r.top + 4,
            }
        };
        desk::wheel_across(over, 1);
        moved("the wheel to the right", &|by| by > 5.0);
        desk::wheel_across(over, 30);
        moved("to the end", &end);
        desk::wheel_across(over, -30);
        moved("and back", &start);
        desk::click(over);
        d.key(VK_RIGHT);
        moved("a key", &|by| by > 5.0 && by < 60.0);
        for _ in 0..10 {
            d.key(VK_RIGHT);
        }
        moved("keys to the end", &end);
        desk::wheel(over, 2);
        d.until("up and down as before", || d.text_rect("Row 0").is_none());
        let by = begin.0 - d.text_at("Size");
        check("without going back", end(by), by);
        desk::wheel(over, -20);
        d.until("and up", || d.text_rect("Row 0").is_some());
        // SAFETY: input on a test machine.
        let ready = unsafe { InitializeTouchInjection(1, TOUCH_FEEDBACK_NONE) };
        check("a finger", ready.is_ok(), ready);
        let down = POINTER_FLAG_DOWN | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
        let stay = POINTER_FLAG_UPDATE | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
        let place = |step: i32| POINT {
            x: over.x + step * 25,
            y: over.y,
        };
        let _ = fingers(&[(0, place(0), down)]);
        for step in 1..=6 {
            let _ = fingers(&[(0, place(step), stay)]);
        }
        let _ = fingers(&[(0, place(6), POINTER_FLAG_UP)]);
        moved("a finger pulls it back", &|by| by < 60.0);
        for _ in 0..10 {
            d.key(VK_RIGHT);
        }
        moved("to the end again", &end);
        // The last column ends where its edge is pulled to.
        d.drag_head(258.0, 228.0);
        d.column_is("a narrower one", "kind", 60.0);
        moved("the view stays within them", &|by| (by - 100.0).abs() < 1.6);
    });
}

/// What the header looks like in the user's hands.
pub fn looks() {
    let (light, dark) = (WindowAppearance::Light, WindowAppearance::Dark);
    for (name, theme, look) in [
        ("own", Theme::fluent(), light),
        ("themed", Theme::macos(), light),
        ("dark", Theme::fluent(), dark),
        ("contrast", Theme::fluent(), light),
    ] {
        if name == "contrast" {
            println!("CONTRAST {:?}", desk::high_contrast(true));
            std::thread::sleep(Duration::from_millis(1500));
        }
        static NAME: Mutex<&str> = Mutex::new("");
        *NAME.lock().unwrap() = name;
        let window = Window::new("Content", || view(WIDE)).size(420.0, 300.0);
        let app = App::new().window(window.appearance(look)).theme(theme);
        let backend = WinUiBackend::new().keep_runtime();
        let done = run(app, backend, |d| {
            let name = *NAME.lock().unwrap();
            let shot = |what: &str| {
                d.settle();
                std::thread::sleep(Duration::from_millis(400));
                let _ = desk::capture_screen(&format!("header-{name}-{what}.bmp"));
            };
            assert!(wait(|| d.text_rect("Row 0").is_some()), "no row");
            desk::click(d.on_head(40.0));
            desk::move_to(d.on_head(50.0));
            shot("hovered");
            desk::press(d.on_head(160.0));
            shot("pressed");
            desk::move_to(d.on_head(20.0));
            desk::move_to(d.on_head(10.0));
            shot("moving");
            desk::move_to(d.on_head(160.0));
            desk::release();
            desk::move_to(d.on_head(120.0));
            shot("edge");
            d.focus("top");
            d.key(VK_TAB);
            shot("focused");
            d.key(VK_RIGHT);
            d.key(VK_RIGHT);
            shot("last");
        });
        check("the app ends well", done.is_ok(), done);
    }
    println!("CONTRAST {:?}", desk::high_contrast(false));
    let ended = Runtime::end();
    check("WinUI ends", ended.is_ok(), ended);
}

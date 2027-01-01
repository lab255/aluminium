//! What is selected in a `LogView`, by what comes to the clipboard: `log-select` (the
//! mouse, a finger and the menu) and `log-select-keys` (the keyboard, and lines in
//! several rows).

use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Input::Pointer::*;

use super::log_cases::{drive, numbered, Shown};
use super::press_cases::fingers;
use super::review_cases::copied;
use super::*;

/// What is selected now.
fn taken(d: &Driver) -> String {
    d.settle();
    copied(|| d.key_with(VK_C, VK_CONTROL))
}

impl Driver {
    /// The rows that are drawn, each in one: what is selected is a piece of its own.
    fn joined(&self) -> Vec<Shown> {
        let mut rows = Vec::<Shown>::new();
        for piece in self.drawn() {
            match rows.last_mut().filter(|row| row.top == piece.top) {
                Some(row) => {
                    row.text += &piece.text;
                    row.right = piece.right;
                }
                None => rows.push(piece),
            }
        }
        rows
    }

    /// The place before character `n` of the row that is `text`, on the screen.
    fn letter(&self, text: &str, n: usize) -> POINT {
        let mut rows = Vec::new();
        let found = wait(|| {
            rows = self.joined();
            rows.iter().any(|row| row.text == text)
        });
        assert!(found, "no row {text:?} in {rows:?}");
        let row = rows.iter().find(|row| row.text == text).unwrap();
        let width = (row.right - row.left) / text.chars().count() as f64;
        let (place, scale) = (self.place(), self.scale());
        let pixels = |from: i32, by: f64| from + (by * scale).round() as i32;
        POINT {
            x: pixels(place.left, row.left + width * n as f64),
            y: pixels(place.top, row.top + 8.0),
        }
    }

    fn drag_to(&self, from: POINT, to: POINT) {
        // No click of the last one's.
        std::thread::sleep(Duration::from_millis(700));
        desk::press(from);
        desk::move_to(to);
        self.settle();
        desk::release();
        self.settle();
    }

    /// `key` with Shift, and with Control too.
    fn shift(&self, key: VIRTUAL_KEY, control: bool) {
        if control {
            desk::key_half(VK_CONTROL, false);
        }
        self.key_with(key, VK_SHIFT);
        if control {
            desk::key_half(VK_CONTROL, true);
        }
        self.settle();
    }
}

pub fn select() {
    drive(false, 0, &numbered(0..100), |d| {
        d.ends_with("it is at its end", "line 99");
        d.drag_to(d.letter("line 92", 5), d.letter("line 94", 4));
        let got = taken(d);
        check("a drag", got == "92\r\nline 93\r\nline", got);
        d.look("log-select");
        // What is selected is drawn for itself, on the accent colour.
        let row = d.drawn().into_iter().find(|row| row.text == "line 93");
        let at = d.letter("line 93", 7);
        let pixel = desk::read_screen(POINT { x: at.x + 2, ..at }, 1, 1).unwrap();
        let accent = pixel[0].abs_diff(pixel[2]) > 60;
        check("it is marked, its end too", accent, (row, pixel));

        d.drag_to(d.letter("line 94", 4), d.letter("line 92", 5));
        let got = taken(d);
        check("upwards", got == "92\r\nline 93\r\nline", got);

        std::thread::sleep(Duration::from_millis(700));
        let at = d.letter("line 95", 6);
        desk::click(at);
        desk::click(at);
        let got = taken(d);
        check("a double click", got == "95", got);
        std::thread::sleep(Duration::from_millis(700));
        desk::click(at);
        let got = taken(d);
        check("a click too late for a third", got == "nothing", got);
        std::thread::sleep(Duration::from_millis(700));
        (0..3).for_each(|_| desk::click(at));
        let got = taken(d);
        check("three clicks", got == "line 95", got);

        // With Shift from where it began.
        std::thread::sleep(Duration::from_millis(700));
        desk::click(d.letter("line 95", 5));
        desk::key_half(VK_SHIFT, false);
        std::thread::sleep(Duration::from_millis(700));
        desk::click(d.letter("line 97", 4));
        desk::key_half(VK_SHIFT, true);
        let got = taken(d);
        check("a click with Shift", got == "95\r\nline 96\r\nline", got);

        // Lines come while the button is down: the view stands, and goes on after.
        std::thread::sleep(Duration::from_millis(700));
        let (from, to) = (d.letter("line 96", 0), d.letter("line 96", 4));
        desk::press(from);
        d.add(&numbered(100..120));
        d.settle();
        let now = d.letter("line 96", 0);
        check("the view stands", now == from, (now, from));
        desk::move_to(to);
        d.settle();
        desk::release();
        d.ends_with("and follows again", "line 119");
        let got = taken(d);
        check("its text is still selected", got == "line", got);

        // Past the upper edge it goes on by itself.
        std::thread::sleep(Duration::from_millis(700));
        desk::press(d.letter("line 110", 4));
        let top = d.place().top;
        desk::move_to(POINT {
            x: from.x,
            y: top - 20,
        });
        let goes = wait(|| {
            let first = d.drawn().into_iter().next();
            let number = first.and_then(|row| row.text.get(5..)?.parse::<u32>().ok());
            number.is_some_and(|number| number <= 60)
        });
        check(
            "a drag past the edge scrolls",
            goes,
            d.rows().first().cloned(),
        );
        desk::release();
        d.settle();
        let stands = d.stands();
        let got = taken(d);
        let lines: Vec<_> = got.split("\r\n").collect();
        let good = lines.len() > 40
            && lines.last() == Some(&"line")
            && lines.first() == stands.first().map(|row| row.text.as_str()).as_ref();
        check(
            "and selects to there",
            good,
            (lines.len(), lines[0], stands.first()),
        );

        // The menu, at a place that is not selected.
        desk::set_clipboard("nothing").unwrap();
        let menu = |item: usize| {
            d.key_with(VK_F10, VK_SHIFT);
            std::thread::sleep(Duration::from_millis(700));
            let _ = desk::capture_screen("log-menu.bmp");
            for _ in 0..item {
                d.key(VK_DOWN);
                d.settle();
            }
            d.key(VK_RETURN);
            std::thread::sleep(Duration::from_millis(400));
        };
        menu(1);
        let got = copied(|| menu(0));
        let count = got.split("\r\n").count();
        let good = count == 120 && got.starts_with("line 0\r\n") && got.ends_with("\r\nline 119");
        check("Select All and Copy of the menu", good, count);

        // A finger scrolls, and leaves what is selected.
        // SAFETY: input on a test machine.
        let ready = unsafe { InitializeTouchInjection(1, TOUCH_FEEDBACK_NONE) };
        check("a finger", ready.is_ok(), ready);
        let down = POINTER_FLAG_DOWN | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
        let stay = POINTER_FLAG_UPDATE | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
        let was = d.stands();
        let from = d.middle();
        let mut done = fingers(&[(0, from, down)]);
        for step in 1..=10 {
            let at = POINT {
                y: from.y - step * 10,
                ..from
            };
            done = done.and(fingers(&[(0, at, stay)]));
        }
        let up = POINT {
            y: from.y - 100,
            ..from
        };
        done = done.and(fingers(&[(0, up, POINTER_FLAG_UP)]));
        check("it moves", done.is_ok(), done);
        let now = d.stands();
        check(
            "the text goes with the finger",
            now.first().map(|r| &r.text) != was.first().map(|r| &r.text),
            (was.first(), now.first()),
        );
        let count = taken(d).split("\r\n").count();
        check("and what is selected stays", count == 120, count);
    });
}

pub fn keys() {
    drive(false, 0, &numbered(0..100), |d| {
        d.ends_with("it is at its end", "line 99");
        desk::click(d.letter("line 95", 5));
        d.until("it has the keyboard", || d.is_log_focused());
        let got = taken(d);
        check("nothing is selected", got == "nothing", got);
        for (key, control, want) in [
            (VK_RIGHT, false, "9"),
            (VK_DOWN, false, "95\r\nline 9"),
            (VK_END, false, "95\r\nline 96"),
            (VK_HOME, false, "95\r\n"),
            (VK_RIGHT, true, "95\r\nline "),
            (VK_LEFT, true, "95\r\n"),
            (VK_LEFT, false, "95"),
            (VK_UP, false, "\r\nline "),
        ] {
            d.shift(key, control);
            let got = taken(d);
            check(&format!("Shift and {}, {control}", key.0), got == want, got);
        }
        d.shift(VK_HOME, true);
        d.starts_with("the other end comes into view", "line 0");
        let got = taken(d);
        let good = got.starts_with("line 0\r\n") && got.ends_with("\r\nline ");
        check("to the start", good, got.len());
        d.key_with(VK_A, VK_CONTROL);
        let got = copied(|| d.key_with(VK_INSERT, VK_CONTROL));
        check(
            "all of it",
            got == numbered(0..100).trim_end().replace('\n', "\r\n"),
            got.len(),
        );
        d.add(&numbered(100..101));
        let count = taken(d).split("\r\n").count();
        check("a new line is not in it", count == 100, count);
    });
    // One line in several rows, and a log that gets a new text.
    let text = "a long line of many words, ".repeat(8);
    drive(true, 0, &format!("first\n{text}\nlast"), |d| {
        d.until("it is there", || d.rows().len() > 4);
        let at = d.letter("first", 2);
        (0..3).for_each(|_| desk::click(at));
        d.shift(VK_DOWN, false);
        d.shift(VK_DOWN, false);
        d.shift(VK_END, true);
        let got = taken(d);
        let want = format!(
            "first\r\n{}\r\nlast",
            "a long line of many words, ".repeat(8)
        );
        check("rows are no lines", got == want, got);
    });
}

/// Set: the app is to show a dialog.
static ASK: AtomicU32 = AtomicU32::new(0);

/// A dialog that comes over a drag ends it, also one that stays inside the log.
pub fn dialog() {
    let log = LogHandle::new();
    log.append(numbered(0..100));
    let ui = move || {
        interval(10, || {
            if ASK.swap(0, Ordering::SeqCst) != 0 {
                let options = AlertOptions::new("Sure?")
                    .button(AlertButton::new("No").role(ButtonRole::Cancel));
                show_alert(options, |_| say("answered"));
            }
        })
        .detach();
        Column::new().padding(20.0).child(LogView::new(&log)).into()
    };
    let window = Window::new("Content", ui).size(420.0, 420.0);
    let done = run(App::new().window(window), WinUiBackend::new(), |d| {
        d.ends_with("it is at its end", "line 99");
        // The places stay, and what is selected is a piece of its own.
        let (from, to) = (d.letter("line 92", 5), d.letter("line 94", 4));
        let (far, other) = (d.letter("line 97", 4), d.letter("line 98", 2));
        let none = d.stands();
        desk::press(from);
        desk::move_to(to);
        d.settle();
        let was = d.stands();
        check("a drag", was != none, was.len());
        ASK.store(1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(700));
        desk::move_to(far);
        d.settle();
        check("behind a dialog it ends", d.stands() == was, d.rows());
        let _ = desk::capture_screen("log-dialog.bmp");
        let at = d.mark();
        d.key(VK_ESCAPE);
        d.until("the answer", || d.since(at).iter().any(|s| s == "answered"));
        desk::move_to(other);
        d.settle();
        check("and stays so after it", d.stands() == was, d.rows());
        desk::release();
        let got = taken(d);
        check("it can be copied", got == "92\r\nline 93\r\nline", got);
    });
    check("the app ends well", done.is_ok(), done);
}

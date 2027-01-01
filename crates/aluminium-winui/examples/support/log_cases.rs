//! `LogView` in the real content, for `content_probe`: `log` (following, the
//! reader's place, the cap, keys and the wheel), `log-wrap` and
//! `log-sideways` (long lines, wrapped and not), `log-wide` (characters that are wider than their column), `log-million`
//! (the last of a million lines).
//!
//! What shows is read from the blocks that draw the rows: they are in UI Automation's
//! raw view only.

use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_END, VK_HOME, VK_PRIOR, VK_RIGHT};

use super::*;

static SENDER: Mutex<Option<LogSender>> = Mutex::new(None);

pub(super) fn numbered(lines: std::ops::Range<usize>) -> String {
    lines.map(|n| format!("line {n}\n")).collect()
}

/// A piece that is drawn: its text, and where it is in the view, in points.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Shown {
    pub text: String,
    pub top: f64,
    pub left: f64,
    pub right: f64,
}

const ROLE: &str = "log";

impl Driver {
    /// It has no identifier: a log has none in the core.
    pub(super) fn log(&self) -> IUIAutomationElement {
        self.of_role(ROLE)
    }

    pub(super) fn of_role(&self, role: &str) -> IUIAutomationElement {
        let find = || {
            // SAFETY: a UI Automation client.
            unsafe {
                let role = windows::Win32::System::Variant::VARIANT::from(role);
                let is = (self.automation)
                    .CreatePropertyCondition(UIA_LocalizedControlTypePropertyId, &role)?;
                self.root.FindFirst(TreeScope_Descendants, &is)
            }
        };
        assert!(wait(|| find().is_ok()), "no {role}");
        find().unwrap()
    }

    pub(super) fn place(&self) -> RECT {
        // SAFETY: a plain read.
        unsafe { self.log().CurrentBoundingRectangle() }.unwrap_or_default()
    }

    pub(super) fn middle(&self) -> POINT {
        let r = self.place();
        POINT {
            x: (r.left + r.right) / 2,
            y: (r.top + r.bottom) / 2,
        }
    }

    pub(super) fn is_log_focused(&self) -> bool {
        // SAFETY: plain reads.
        let role = unsafe {
            (self.automation.GetFocusedElement()).and_then(|e| e.CurrentLocalizedControlType())
        };
        role.is_ok_and(|role| role == ROLE)
    }

    /// Whether the two dark points of a focus ring are along its upper edge.
    fn has_ring(&self, name: &str, want: bool) {
        self.away();
        self.settle();
        std::thread::sleep(Duration::from_millis(200));
        let (at, x) = (self.place(), self.middle().x);
        let point = POINT { x, y: at.top };
        // Two points: 2 pixels at 100 %, 3 at 150 %.
        let thick = (2.0 * self.scale()).round() as usize;
        let shot = desk::read_screen(point, 1, thick as i32 + 1).unwrap();
        let light: Vec<u8> = shot.chunks(4).map(|c| c[0]).collect();
        let has = light[..thick].iter().all(|l| *l < 90) && light[thick] > 150;
        check(name, has == want, light);
    }

    pub(super) fn add(&self, text: &str) {
        SENDER.lock().unwrap().as_ref().unwrap().append(text);
    }

    pub(super) fn inside(&self, from: &IUIAutomationElement) -> Vec<IUIAutomationElement> {
        // SAFETY: a UI Automation client.
        unsafe {
            let walker = self.automation.RawViewWalker().unwrap();
            let mut next = walker.GetFirstChildElement(from);
            let mut all = Vec::new();
            while let Ok(element) = next {
                next = walker.GetNextSiblingElement(&element);
                all.push(element);
            }
            all
        }
    }

    /// What is drawn, from top to bottom.
    pub(super) fn drawn(&self) -> Vec<Shown> {
        let log = self.log();
        let (r, scale) = (self.place(), self.scale());
        let points = |x: i32, from: i32| f64::from(x - from) / scale;
        let mut all: Vec<_> = (self.inside(&log).iter())
            .filter_map(|element| {
                // SAFETY: plain reads.
                let (kind, text, at) = unsafe {
                    (
                        element.CurrentControlType().ok()?,
                        element.CurrentName().ok()?.to_string(),
                        element.CurrentBoundingRectangle().ok()?,
                    )
                };
                let shows = kind == UIA_TextControlTypeId && !text.is_empty();
                (shows && at.bottom > at.top).then(|| Shown {
                    text,
                    top: points(at.top, r.top),
                    left: points(at.left, r.left),
                    right: points(at.right, r.left),
                })
            })
            .collect();
        all.sort_by(|a, b| (a.top, a.left).partial_cmp(&(b.top, b.left)).unwrap());
        all
    }

    pub(super) fn rows(&self) -> Vec<String> {
        self.drawn().into_iter().map(|row| row.text).collect()
    }

    /// The last row is `text`, whole, and above the edge.
    pub(super) fn ends_with(&self, what: &str, text: &str) {
        let (mut saw, mut room) = (None, 0.0);
        let good = wait(|| {
            let r = self.place();
            room = f64::from(r.bottom - r.top) / self.scale();
            saw = self.drawn().pop();
            (saw.as_ref()).is_some_and(|row| row.text == text && row.top + 17.0 <= room - 5.0)
        });
        check(what, good, (saw, room));
    }

    pub(super) fn starts_with(&self, what: &str, text: &str) {
        let mut saw = None;
        let good = wait(|| {
            saw = self.drawn().into_iter().next();
            saw.as_ref().is_some_and(|row| row.text == text)
        });
        check(what, good, saw);
    }

    /// Once the view stands: one place ten times.
    pub(super) fn stands(&self) -> Vec<Shown> {
        let (mut last, mut same) = (self.drawn(), 0);
        let stands = wait(|| {
            let now = self.drawn();
            same = if now == last { same + 1 } else { 0 };
            last = now;
            same == 10
        });
        check("it stands", stands, last.first());
        last
    }

    /// How far the bar says it is, in parts of a hundred.
    fn percent(&self) -> f64 {
        self.percents().1
    }

    /// Sideways, and down.
    pub(super) fn percents(&self) -> (f64, f64) {
        let log = self.log();
        let found = (self.inside(&log).into_iter()).find_map(|element| {
            // SAFETY: a UI Automation client.
            unsafe {
                let pattern = element.GetCurrentPattern(UIA_ScrollPatternId).ok()?;
                let pattern = pattern.cast::<IUIAutomationScrollPattern>().ok()?;
                let sideways = pattern.CurrentHorizontalScrollPercent().ok()?;
                Some((sideways, pattern.CurrentVerticalScrollPercent().ok()?))
            }
        });
        found.unwrap_or((f64::NAN, f64::NAN))
    }
}

/// Rows of one height, one under the other. What shows of the first may be less.
fn is_even(rows: &[Shown]) -> bool {
    let steps: Vec<f64> = rows[1..].windows(2).map(|r| r[1].top - r[0].top).collect();
    steps
        .iter()
        .all(|step| *step > 10.0 && (step - steps[0]).abs() < 1.1)
}

/// `max`: the cap. The app opens it with `before` in it.
pub(super) fn drive(wrap: bool, max: u32, before: &str, cases: fn(&Driver)) {
    let log = LogHandle::new();
    log.append(before);
    *SENDER.lock().unwrap() = Some(log.sender());
    let ui = move || {
        let log = LogView::new(&log).wrap(wrap).max_lines(max);
        Column::new()
            .padding(20.0)
            .spacing(10.0)
            .child(plain("top"))
            .child(log)
            .child(plain("last"))
            .into()
    };
    let window = Window::new("Content", ui).size(420.0, 420.0);
    let done = run(App::new().window(window), WinUiBackend::new(), cases);
    check("the app ends well", done.is_ok(), done);
}

pub fn log() {
    drive(true, 250, &numbered(0..200), |d| {
        d.ends_with("it opens at the end", "line 199");
        let rows = d.stands();
        check("rows of one height", is_even(&rows), rows.len());
        check("the bar too", d.percent() == 100.0, d.percent());
        d.look("log");
        d.add("line 200\nline");
        d.ends_with("it follows", "line");
        d.add(" 201\n");
        d.ends_with("the last line goes on", "line 201");

        // The user reads.
        let at = d.middle();
        desk::wheel(at, -3);
        d.until("the wheel goes up", || {
            d.rows().last().is_some_and(|l| l != "line 201")
        });
        let reads = d.stands();
        d.add(&numbered(202..240));
        d.settle();
        let now = d.stands();
        check("their text stays", now == reads, (&reads[0], now.first()));
        // The cap cuts far above them.
        d.add(&numbered(240..270));
        d.settle();
        let now = d.stands();
        check(
            "and when the cap cuts",
            now == reads,
            (&reads[0], now.first()),
        );
        // Past what they read: the first that is left.
        let first: usize = reads[0].text[5..].parse().unwrap();
        d.add(&numbered(270..first + 260));
        d.settle();
        d.starts_with("their line goes", &format!("line {}", first + 10));
        let last = first + 259;

        // Keys. A press gives it the focus.
        desk::click(at);
        d.until("a press gives the focus", || d.is_log_focused());
        d.key(VK_END);
        d.ends_with("End", &format!("line {last}"));
        let last = last + 1;
        d.add(&numbered(last..last + 1));
        d.ends_with("it follows again", &format!("line {last}"));
        let page = d.stands().len();
        d.key(VK_PRIOR);
        d.settle();
        let now = d.stands();
        check(
            "a page up",
            now.last().is_some_and(|l| {
                let to = last - (page - 2);
                (to..=to + 1).any(|n| l.text == format!("line {n}"))
            }),
            (page, now.last()),
        );
        d.key(VK_HOME);
        d.starts_with("Home", &format!("line {}", first + 11));
        d.key(VK_DOWN);
        d.starts_with("down", &format!("line {}", first + 12));
        d.key(VK_TAB);
        d.until("Tab leaves it", || d.focused() == "last");
        d.key_with(VK_TAB, VK_SHIFT);
        d.until("and comes back", || d.is_log_focused());
        d.has_ring("a key shows the ring", true);
        d.look("log-keys");
        desk::click(at);
        d.has_ring("a press hides it", false);

        SENDER.lock().unwrap().as_ref().unwrap().clear();
        d.until("it is empty", || d.rows().is_empty());
        d.add("new\n");
        d.ends_with("and begins again", "new");
        let row = d.drawn().remove(0);
        check("at the top", row.top < 12.0, row);
    });
}

fn long_text() -> String {
    let long = |n: usize| {
        let words: Vec<_> = (0..40).map(|w| format!("w{n}.{w}")).collect();
        words.join(" ") + "\n"
    };
    (0..60).map(long).collect()
}

pub fn wrap() {
    drive(true, 0, &long_text(), |d| {
        d.ends_with("the last row", "w59.37 w59.38 w59.39");
        let rows = d.stands();
        let width = f64::from(d.place().right - d.place().left) / d.scale();
        check("rows of one height", is_even(&rows), rows.len());
        let widest = rows.iter().map(|r| r.right).fold(0.0, f64::max);
        check("no row is wider", widest <= width - 13.0, (widest, width));
        check("nor much less wide", widest > width - 80.0, widest);
        d.look("log-wrap");
    });
}

pub fn sideways() {
    drive(false, 0, &long_text(), |d| {
        d.until("it opens at the end", || {
            d.drawn()
                .last()
                .is_some_and(|r| r.text.starts_with("w59.0 "))
        });
        let rows = d.stands();
        check("each line is a row", is_even(&rows), rows.len());
        check("from the left", rows[0].left < 13.0, rows[0].left);
        desk::click(d.middle());
        for _ in 0..3 {
            d.key(VK_RIGHT);
        }
        d.until("sideways", || d.percents().0 > 5.0);
        let was = d.percents().0;
        d.add(&numbered(0..3));
        d.settle();
        let now = d.percents();
        check(
            "following keeps the place sideways",
            now == (was, 100.0),
            (was, now),
        );
        d.add(&long_end());
        d.settle();
        let last = d.stands().pop();
        let long = last.as_ref().is_some_and(|r| r.text.starts_with("end0 "));
        check("it follows", long, last);
        // To the end of the long line: what is drawn is the part that shows.
        for _ in 0..160 {
            d.key(VK_RIGHT);
        }
        d.until("its end", || {
            let last = d.drawn().pop();
            last.is_some_and(|r| r.text.ends_with("end159 ") && !r.text.contains("end9 "))
        });
        d.look("log-sideways");
    });
}

fn long_end() -> String {
    (0..160).map(|n| format!("end{n} ")).collect::<String>() + "\n"
}

pub fn wide() {
    const WIDE: [&str; 6] = [
        "\u{65e5}\u{672c}\u{8a9e}\u{306e}\u{30ed}\u{30b0}\u{3067}\u{3059}\u{3002}",
        "a\tb\tc",
        "\u{1f469}\u{200d}\u{1f4bb}\u{1f680}\u{2705} done",
        "e\u{301}t\u{e9} \u{2500}\u{2500}\u{2588}\u{2588} 100 %",
        "\u{1b}[32mgreen\u{1b}[0m",
        "\u{d55c}\u{ad6d}\u{c5b4} \u{0440}\u{0443}\u{0441}\u{0441}\u{043a}\u{0438}\u{0439}",
    ];
    let text: String = (0..300)
        .map(|n| format!("{n} {}\n", [WIDE[n % 6]; 9].join(" ")))
        .collect();
    drive(true, 0, &text, |d| {
        d.until("the last line shows", || {
            d.drawn().iter().any(|r| r.text.starts_with("299 "))
        });
        let rows = d.stands();
        let width = f64::from(d.place().right - d.place().left) / d.scale();
        let widest = rows.iter().map(|r| r.right).fold(0.0, f64::max);
        check(
            "no row is wider than the view",
            widest <= width - 1.0,
            (widest, width),
        );
        d.look("log-wide");
        // Up, step by step: no step jumps, though each brings guesses into view.
        desk::click(d.middle());
        let lines = |pieces: &[Shown]| {
            let mut lines: Vec<(f64, String)> = Vec::new();
            for piece in pieces {
                match lines.last_mut() {
                    Some((top, text)) if *top == piece.top => *text += &piece.text,
                    _ => lines.push((piece.top, piece.text.clone())),
                }
            }
            lines
        };
        let (mut was, mut wrong) = (lines(&rows), Vec::new());
        for step in 0..60 {
            d.key(windows::Win32::UI::Input::KeyboardAndMouse::VK_UP);
            d.settle();
            let now = lines(&d.drawn());
            // Of the first and the last a part may show.
            let same = (was[1..was.len() - 1].iter().zip(&now[2..]))
                .all(|(was, now)| was.1 == now.1 && ((now.0 - was.0) - 17.0).abs() <= 1.0);
            if !same || now.len() + 1 < was.len() {
                wrong.push((step, was[1].clone(), now[2].clone()));
            }
            was = now;
        }
        check("each step is one row", wrong.is_empty(), wrong);
        d.look("log-wide-up");
    });
}

pub fn million() {
    drive(true, 0, "", |d| {
        let start = Instant::now();
        for from in (0..1_000_000).step_by(20_000) {
            d.add(&numbered(from..from + 20_000));
        }
        let end = start + Duration::from_secs(60);
        while Instant::now() < end && d.rows().last().is_none_or(|l| l != "line 999999") {
            std::thread::sleep(Duration::from_millis(100));
        }
        println!("FILLED in {:?}", start.elapsed());
        d.ends_with("the last line", "line 999999");
        let rows = d.stands();
        check("rows of one height", is_even(&rows), &rows);
        d.look("log-million");
        d.add("line 1000000\n");
        d.ends_with("one more", "line 1000000");
        // A notch and back.
        let at = d.middle();
        desk::wheel(at, -1);
        d.until("a notch up", || {
            d.rows().last().is_some_and(|l| l != "line 1000000")
        });
        let rows = d.stands();
        check("still of one height", is_even(&rows), &rows);
        desk::wheel(at, 2);
        d.ends_with("and down", "line 1000000");
        d.add("line 1000001\n");
        d.ends_with("it follows", "line 1000001");
        desk::click(at);
        d.key(VK_PRIOR);
        let rows = d.stands();
        check("a page up", is_even(&rows), rows.last());
        // Row by row, each of them once.
        let mut last: Vec<String> = Vec::new();
        for _ in 0..5 {
            d.key(windows::Win32::UI::Input::KeyboardAndMouse::VK_UP);
            d.settle();
            last.extend(d.rows().last().cloned());
        }
        let numbers: Vec<i64> = last.iter().filter_map(|l| l[5..].parse().ok()).collect();
        let down = numbers.windows(2).all(|n| n[0] - n[1] == 1);
        check("row by row", down && numbers.len() == 5, numbers);
        d.key(VK_HOME);
        d.starts_with("the first line", "line 0");
        d.key(VK_END);
        d.ends_with("the end", "line 1000001");
    });
}

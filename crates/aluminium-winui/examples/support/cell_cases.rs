//! `CellGrid` in the real content, for `content_probe`: `cells` (what shows, as it
//! scrolls by itself and by the wheel, and the mouse), `cells-keys` (text, accents, keys
//! and the focus), `cells-compose` (an input method), `cells-read` (a screen reader), `cells-dialog` (nothing reaches it from
//! behind a dialog), `cells-edit` (the Edit menu) and `cells-flood` (what a busy program costs).
//!
//! Each line has a colour of its own, so a strip of the screen says which lines are
//! where.

use std::cell::RefCell;

use aluminium::prelude::{
    Ansi, CellCursor, CellGrid, CellGridHandle, CellGridSender, CellInput, CellStyle,
};
use windows::core::BSTR;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

use super::read_cases::{places, text_of};
use super::review_cases::copied;
use super::*;
use crate::compose_text::{Draft, Service};

static SENDER: Mutex<Option<CellGridSender>> = Mutex::new(None);

/// What shows has stood still for this long: the wheel's way is over by then.
const STANDS: Duration = Duration::from_millis(500);

fn sender() -> CellGridSender {
    SENDER.lock().unwrap().clone().unwrap()
}

/// The colour of line `n`.
fn color(n: usize) -> [u8; 3] {
    [53, 91, 37].map(|by| n * by % 200 + 40).map(|c| c as u8)
}

/// A program prints lines, each at the bottom.
fn print(lines: std::ops::Range<usize>) {
    for n in lines {
        sender().update(|frame| {
            let rows = frame.size().rows;
            let [r, g, b] = color(n);
            let style = CellStyle::new().background(Rgba::rgb(r, g, b));
            frame.scroll(0..rows, 1);
            frame.put(rows - 1, 0, &format!("{:<30}", format!("line {n}")), style);
            frame.cursor(Some(CellCursor::new(rows - 1, 32)));
        });
    }
}

impl Driver {
    fn grid(&self) -> IUIAutomationElement {
        self.of_role("terminal")
    }

    fn grid_place(&self) -> RECT {
        // SAFETY: a plain read.
        unsafe { self.grid().CurrentBoundingRectangle() }.unwrap_or_default()
    }

    /// Which lines show, and how many pixels of each, from top to bottom.
    fn strip(&self) -> Vec<(usize, usize)> {
        let r = self.grid_place();
        let at = POINT {
            x: r.left + (130.0 * self.scale()) as i32,
            y: r.top,
        };
        let pixels = desk::read_screen(at, 1, r.bottom - r.top).unwrap();
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for pixel in pixels.chunks(4) {
            let shows = [pixel[2], pixel[1], pixel[0]];
            // Two lines of one colour are 200 apart.
            let known = runs.iter().find(|run| run.0 != usize::MAX);
            let from = known.map_or(0, |run| run.0.max(50) - 50);
            let line = (0..400).map(|n| n + from).find(|n| color(*n) == shows);
            let line = line.unwrap_or(usize::MAX);
            match runs.last_mut() {
                Some(run) if run.0 == line => run.1 += 1,
                _ => runs.push((line, 1)),
            }
        }
        runs
    }

    /// Once the view stands: whole rows of one height, one line after the other. The
    /// first may show in part, and under the last there may be nothing.
    fn rows_are_right(&self, what: &str) -> Vec<(usize, usize)> {
        self.away();
        let mut strip = Vec::new();
        let mut since = Instant::now();
        let good = wait(|| {
            let now = self.strip();
            if now != strip {
                since = Instant::now();
            }
            strip = now;
            // Two looks alike are not enough: a slow frame of the wheel's way is one.
            let stands = since.elapsed() >= STANDS;
            let mut lines = strip.clone();
            lines.retain(|run| run.0 != usize::MAX);
            let whole = &lines[1.min(lines.len())..];
            stands
                && whole.len() > 5
                && lines.windows(2).all(|two| two[1].0 == two[0].0 + 1)
                && whole[..whole.len() - 1]
                    .iter()
                    .all(|run| run.1 == whole[0].1)
                && lines[0].1 <= whole[0].1
        });
        check(what, good, &strip);
        strip.retain(|run| run.0 != usize::MAX);
        strip
    }

    /// Print lines, and wait until the last is there. Rows that stand for a moment may
    /// still have some to come.
    fn prints(&self, lines: std::ops::Range<usize>) {
        let last = lines.end - 1;
        print(lines);
        self.until("the last line comes", || {
            self.strip().iter().any(|run| run.0 == last)
        });
    }

    fn cells_with(&self, text: &str) -> IUIAutomationTextRange {
        // SAFETY: a UI Automation client.
        unsafe {
            let pattern = self.grid().GetCurrentPattern(UIA_TextPatternId).unwrap();
            let pattern: IUIAutomationTextPattern = pattern.cast().unwrap();
            let all = pattern.DocumentRange().unwrap();
            all.FindText(&BSTR::from(text), false, false).unwrap()
        }
    }

    /// The middle of the cell at the start of `text`.
    fn cell(&self, text: &str) -> POINT {
        let place = places(&self.cells_with(text))[0];
        let width = place[2] / text.chars().count() as f64;
        POINT {
            x: (place[0] + width / 2.0) as i32,
            y: (place[1] + place[3] / 2.0) as i32,
        }
    }
}

fn window_with(grid: fn(CellGrid) -> CellGrid, cases: fn(&Driver)) {
    let handle = CellGridHandle::new();
    *SENDER.lock().unwrap() = Some(handle.sender());
    let ui = move || {
        let shown = CellGrid::new(&handle).label("console").on_input(|input| {
            if !matches!(input, CellInput::Pointer(_)) {
                say(format!("{input:?}"));
            }
        });
        Column::new()
            .padding(20.0)
            .spacing(10.0)
            .child(plain("top"))
            .child(grid(shown).flex_grow(1.0))
            .child(plain("last"))
            .into()
    };
    let window = Window::new("Content", ui).size(460.0, 420.0);
    let done = run(App::new().window(window), WinUiBackend::new(), cases);
    check("the app ends well", done.is_ok(), done);
}

pub fn cells() {
    window_with(
        |grid| grid,
        |d| {
            d.prints(0..60);
            let rows = d.rows_are_right("the rows stand");
            check(
                "the last is at the bottom",
                rows.last().unwrap().0 == 59,
                (),
            );
            d.prints(60..75);
            let rows = d.rows_are_right("fifteen more");
            let last = rows.last().unwrap().0;
            check("it goes along", last == 74, last);
            d.look("cells");

            // The user scrolls, and what comes leaves the view where it is.
            let r = d.grid_place();
            let at = POINT {
                x: (r.left + r.right) / 2,
                y: (r.top + r.bottom) / 2,
            };
            desk::wheel(at, -2);
            d.until("the wheel goes up", || {
                d.strip().iter().all(|run| run.0 != 74)
            });
            let was = d.rows_are_right("the rows after the wheel");
            print(75..90);
            d.settle();
            let now = d.rows_are_right("the rows after more came");
            check("the view stays", now == was, (was.first(), now.first()));
            desk::wheel(at, 20);
            d.until("the wheel goes to the end", || {
                d.strip().iter().any(|run| run.0 == 89)
            });
            d.prints(90..100);
            let rows = d.rows_are_right("the rows at the end");
            check("it goes along again", rows.last().unwrap().0 == 99, ());

            // A part of the screen scrolls, down and up.
            sender().update(|frame| frame.scroll(2..8, -2));
            d.settle();
            sender().update(|frame| frame.scroll(2..8, 2));
            d.settle();
            d.away();
            let gaps = d.strip();
            let missing = gaps.iter().filter(|run| run.0 == usize::MAX).count();
            check("a region keeps its rows", missing >= 1, gaps);
            d.look("cells-region");

            // The mouse selects, and the keys copy.
            d.prints(100..160);
            d.rows_are_right("a clean screen");
            let (from, to) = (d.cell("line 155"), d.cell("line 157"));
            std::thread::sleep(Duration::from_millis(700));
            desk::press(from);
            desk::move_to(to);
            d.settle();
            desk::release();
            d.settle();
            let got = copied(|| d.key_with(VK_C, VK_CONTROL));
            let good = got.starts_with("line 155") && got.contains("line 156");
            check("a drag selects", good, got);
            d.look("cells-select");
            std::thread::sleep(Duration::from_millis(700));
            desk::click(to);
            desk::click(to);
            d.settle();
            let got = copied(|| d.key_with(VK_C, VK_CONTROL));
            check("a double click selects a word", got == "line", got);
        },
    );
}

pub fn keys() {
    window_with(
        |grid| {
            interval(20, || {
                if BEHIND.swap(0, Ordering::SeqCst) == 1 {
                    // US International: its dead keys.
                    // SAFETY: a layout of the system's, for this thread.
                    let loaded =
                        unsafe { LoadKeyboardLayoutW(windows::core::w!("00020409"), KLF_ACTIVATE) };
                    say(format!("layout {}", loaded.is_ok()));
                }
            })
            .detach();
            grid
        },
        |d| {
            print(0..40);
            let r = d.grid_place();
            let middle = POINT {
                x: (r.left + r.right) / 2,
                y: (r.top + r.bottom) / 2,
            };
            let at = d.mark();
            desk::click(middle);
            d.told("a press brings the focus", at, &["Focus(true)"]);
            let at = d.mark();
            for key in [VK_A, VK_SPACE, VK_1] {
                d.key(key);
            }
            d.key_with(VK_B, VK_SHIFT);
            let typed = ["Text(\"a\")", "Text(\" \")", "Text(\"1\")", "Text(\"B\")"];
            d.told("letters", at, &typed);
            let at = d.mark();
            desk::type_text("\u{e9}\u{65e5}\u{1f680}");
            let typed = [
                "Text(\"\u{e9}\")",
                "Text(\"\u{65e5}\")",
                "Text(\"\u{1f680}\")",
            ];
            d.told("what no key has", at, &typed);
            let at = d.mark();
            for key in [VK_RETURN, VK_TAB, VK_ESCAPE, VK_BACK, VK_UP, VK_F5] {
                d.key(key);
            }
            d.key_with(VK_D, VK_CONTROL);
            d.key_with(VK_TAB, VK_SHIFT);
            d.settle();
            let keys: Vec<_> = d.since(at);
            let names = [
                "Enter",
                "Tab",
                "Escape",
                "Backspace",
                "ArrowUp",
                "F(5)",
                "'d'",
                "Tab",
            ];
            let good = keys.len() == names.len()
                && keys
                    .iter()
                    .zip(names)
                    .all(|(key, name)| key.starts_with("Key") && key.contains(name));
            check("keys", good, keys);
            let at = d.mark();
            d.key_with(VK_TAB, VK_CONTROL);
            d.told(
                "Ctrl+Tab leaves it",
                at,
                &["Focus(false)", "focus last true"],
            );
            d.look("cells-left");
            let at = d.mark();
            d.key_with(VK_TAB, VK_SHIFT);
            d.told(
                "and it comes back",
                at,
                &["focus last false", "Focus(true)"],
            );
            d.look("cells-focus");

            // An accent and its letter.
            let at = d.mark();
            BEHIND.store(1, Ordering::SeqCst);
            d.told("another layout", at, &["layout true"]);
            let quote = VK_OEM_7;
            let at = d.mark();
            d.key(quote);
            d.settle();
            check("an accent waits", d.since(at).is_empty(), d.since(at));
            d.look("cells-accent");
            d.key(VK_E);
            d.told("and its letter", at, &["Text(\"\u{e9}\")"]);
            let at = d.mark();
            d.key_with(quote, VK_SHIFT);
            d.key_with(VK_U, VK_SHIFT);
            d.told("with Shift for both", at, &["Text(\"\u{dc}\")"]);
            let at = d.mark();
            d.key(quote);
            d.key(VK_LEFT);
            d.key(VK_E);
            d.settle();
            let said = d.since(at);
            let good = said.len() == 2 && said[0].contains("ArrowLeft") && said[1] == "Text(\"e\")";
            check("another key ends the accent", good, said);
            let at = d.mark();
            d.key(quote);
            d.leave();
            d.come_back();
            d.key(VK_E);
            d.ends("and so does another window", at, &["Text(\"e\")"]);

            // What is typed while the view is up in the history brings it back.
            // Also while the wheel still turns.
            for _ in 0..6 {
                desk::wheel(middle, -3);
                d.until("up", || d.strip().iter().all(|run| run.0 != 39));
                d.key(VK_A);
                d.until("typing goes to the end", || {
                    d.strip().iter().any(|run| run.0 == 39)
                });
                let rows = d.rows_are_right("and stays there");
                check("at the end", rows.last().unwrap().0 == 39, ());
            }
            desk::set_clipboard("from elsewhere").unwrap();
            let at = d.mark();
            d.key_with(VK_INSERT, VK_SHIFT);
            d.ends("it pastes", at, &["Paste(\"from elsewhere\")"]);
        },
    );
}

pub fn read() {
    window_with(
        |grid| grid,
        |d| {
            d.prints(0..100);
            d.rows_are_right("the rows stand");
            let grid = d.grid();
            // SAFETY: a UI Automation client.
            unsafe {
                let kind = grid.CurrentControlType();
                check("a document", kind == Ok(UIA_DocumentControlTypeId), kind);
                let name = grid.CurrentName().unwrap_or_default().to_string();
                check("its name", name == "console", name);
                let pattern = grid.GetCurrentPattern(UIA_TextPatternId).unwrap();
                let pattern: IUIAutomationTextPattern = pattern.cast().unwrap();
                let all = text_of(&pattern.DocumentRange().unwrap());
                let whole = all.contains("line 0") && all.contains("line 99");
                check("all of its text", whole, all.len());
                let seen = pattern.GetVisibleRanges().and_then(|all| all.GetElement(0));
                let seen = text_of(&seen.unwrap());
                let shown = d.strip();
                let first = format!("line {}", shown[0].0);
                check("what is in view", seen.starts_with(&first), (seen, first));

                let range = d.cells_with("line 42");
                range.ScrollIntoView(true).unwrap();
                d.until("it is brought to the top", || d.strip()[0].0 == 42);
                d.rows_are_right("and the rows are right");
                let (place, r) = (places(&range), d.grid_place());
                let good = place.len() == 1
                    && (place[0][1] - f64::from(r.top)).abs() < 2.0
                    && (place[0][0] - f64::from(r.left)).abs() < 2.0;
                check("where it is", good, (place, r));
                let point = d.cell("line 44");
                let under = pattern.RangeFromPoint(point).unwrap();
                under.ExpandToEnclosingUnit(TextUnit_Line).unwrap();
                let under = text_of(&under);
                check("what is at a point", under.starts_with("line 44"), under);

                range.Select().unwrap();
                d.settle();
                let now = pattern.GetSelection().and_then(|all| all.GetElement(0));
                let now = text_of(&now.unwrap());
                check("it is selected", now == "line 42", now);
                let scroll = grid.GetCurrentPattern(UIA_ScrollPatternId).unwrap();
                let scroll: IUIAutomationScrollPattern = scroll.cast().unwrap();
                scroll
                    .SetScrollPercent(UIA_ScrollPatternNoScroll, 0.0)
                    .unwrap();
                d.until("to the start", || d.strip().iter().any(|run| run.0 == 0));
                scroll
                    .SetScrollPercent(UIA_ScrollPatternNoScroll, 100.0)
                    .unwrap();
                d.until("to the end", || d.strip().iter().any(|run| run.0 == 99));
                d.rows_are_right("the rows at the end");
            }
        },
    );
}

pub fn dialog() {
    window_with(
        |grid| {
            interval(20, || {
                if BEHIND.swap(0, Ordering::SeqCst) == 1 {
                    let options = AlertOptions::new("Sure?")
                        .button(AlertButton::new("No").role(ButtonRole::Default));
                    show_alert(options, |_| say("answered"));
                    say("asked");
                }
            })
            .detach();
            grid
        },
        |d| {
            d.prints(0..40);
            d.rows_are_right("the rows stand");
            let from = d.cell("line 30");
            desk::click(from);
            d.settle();
            desk::press(from);
            let at = d.mark();
            BEHIND.store(1, Ordering::SeqCst);
            d.until("it asks", || d.since(at).iter().any(|s| s == "asked"));
            desk::move_to(d.cell("line 35"));
            desk::release();
            d.settle();
            // SAFETY: a UI Automation client.
            let selects = unsafe { d.cells_with("line 33").Select() };
            check("nobody selects behind it", selects.is_err(), selects);
            // What comes still shows, once the dialog has gone: it dims the colours.
            print(40..50);
            d.settle();
            let at = d.mark();
            d.key(VK_A);
            d.key(VK_RETURN);
            d.until("the answer", || d.since(at).iter().any(|s| s == "answered"));
            let said = d.since(at);
            let typed = said.iter().any(|s| s.starts_with("Text"));
            check("no letter goes behind it", !typed, said);
            let rows = d.rows_are_right("what came meanwhile shows");
            check("to the last", rows.last().unwrap().0 == 49, ());
            let at = d.mark();
            d.key(VK_A);
            d.ends("letters come again", at, &["Text(\"a\")"]);
        },
    );
}

/// An input method writes into it: one of our own, which says what it does by the
/// Text Services Framework as a real one does.
pub fn compose() {
    window_with(
        |grid| {
            SERVICE.set(Some(Service::start().expect("the thread's text services")));
            interval(20, || {
                let work = std::mem::take(&mut *WORK.lock().unwrap());
                for work in work {
                    let done = SERVICE.with_borrow(|s| write(s.as_ref().unwrap(), &work));
                    say(format!(
                        "{work}: {}",
                        done.unwrap_or_else(|why| why.to_string())
                    ));
                }
            })
            .detach();
            grid
        },
        |d| {
            let write = |work: &[&str]| {
                let at = d.mark();
                *WORK.lock().unwrap() = work.iter().map(|work| work.to_string()).collect();
                let last = format!("{}: ", work.last().unwrap());
                let done = wait(|| d.since(at).iter().any(|said| said.starts_with(&last)));
                check(&format!("it did {work:?}"), done, d.since(at));
                d.settle();
                at
            };
            // What came of it, and not what the input method says.
            let came = |what: &str, at: usize, want: &[&str]| {
                let mut said = d.since(at);
                said.retain(|said| said.starts_with("Text") || said.starts_with("Key"));
                check(what, said == want, d.since(at));
            };
            d.prints(0..40);
            d.rows_are_right("the rows stand");
            let at = d.mark();
            desk::click(d.cell("line 35"));
            d.told("a press brings the focus", at, &["Focus(true)"]);

            let at = write(&["draft \u{306b}", "draft \u{306b}\u{307b}"]);
            came("nothing is told before it ends", at, &[]);
            d.away();
            d.look("cells-compose");
            let at = write(&["where"]);
            let r = d.grid_place();
            // In the last line, 32 cells before the cursor, and four that are composed.
            // Our input method asks about all of them.
            let word = places(&d.cells_with("line 39"))[0];
            let (top, row, cell) = (word[1], word[3], word[2] / 7.0);
            let want = [
                f64::from(r.left) + 32.0 * cell,
                top,
                f64::from(r.left) + 36.0 * cell,
                top + row,
            ];
            let said = d.since(at).remove(0);
            let place: Vec<f64> = (said["where: ".len()..].split(' '))
                .filter_map(|n| n.parse().ok())
                .collect();
            let good = place.len() == 4 && place.iter().zip(want).all(|(a, b)| (a - b).abs() < 3.0);
            check("it hears where the text is", good, (said, want));
            // While it composes, its keys are not the program's.
            let at = d.mark();
            d.key(VK_RETURN);
            d.key(VK_A);
            d.settle();
            came("no key goes past it", at, &[]);
            let at = write(&["draft \u{65e5}\u{672c}", "end"]);
            came("what it ends with", at, &["Text(\"\u{65e5}\u{672c}\")"]);
            d.away();
            d.look("cells-composed");
            let at = d.mark();
            d.key(VK_A);
            d.ends("keys are text again", at, &["Text(\"a\")"]);

            let at = write(&["draft x", "end", "draft y\u{1f680}", "end", "draft z"]);
            came(
                "one after the other",
                at,
                &["Text(\"x\")", "Text(\"y\u{1f680}\")"],
            );
            let at = write(&["cancel"]);
            came("taken back", at, &[]);
            let at = write(&["insert q"]);
            came("without composing", at, &["Text(\"q\")"]);

            // It leaves the grid, or a dialog comes: what is not finished is nobody's.
            let at = write(&["draft gone"]);
            d.click("last");
            d.until("it has lost the focus", || {
                d.since(at).iter().any(|s| s == "Focus(false)")
            });
            d.settle();
            came("nobody gets the draft", at, &[]);
            write(&["forget"]);
            let at = d.mark();
            desk::click(d.cell("line 35"));
            d.until("it has it again", || {
                d.since(at).iter().any(|s| s == "Focus(true)")
            });
            let at = write(&["draft back", "end"]);
            came("and it is written into", at, &["Text(\"back\")"]);
            write(&["draft asked"]);
            let at = write(&["ask"]);
            d.settle();
            came("nobody gets it behind a dialog", at, &[]);
            d.key(VK_RETURN);
            d.until("the answer", || d.since(at).iter().any(|s| s == "answered"));
            write(&["forget"]);
            let at = write(&["draft after", "end"]);
            came("and after it", at, &["Text(\"after\")"]);

            // Another takes its context out of the document.
            write(&["take out"]);
            let at = write(&["draft new", "end"]);
            came("there is a new one", at, &["Text(\"new\")"]);
        },
    );
}

thread_local! {
    static SERVICE: RefCell<Option<Service>> = const { RefCell::new(None) };
    static DRAFT: RefCell<Option<Draft>> = const { RefCell::new(None) };
}

static WORK: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn write(service: &Service, work: &str) -> windows::core::Result<String> {
    let (what, text) = work.split_once(' ').unwrap_or((work, ""));
    match what {
        "draft" => {
            let draft = DRAFT.take().map_or_else(|| service.begin(), Ok)?;
            let done = service.draft(&draft, text);
            DRAFT.set(Some(draft));
            done?;
        }
        "end" | "cancel" => service.end(DRAFT.take().expect("a composition"), what == "end")?,
        "insert" => service.insert(text)?,
        "forget" => drop(DRAFT.take()),
        "take" => service.take_out()?,
        "ask" => {
            let options =
                AlertOptions::new("Sure?").button(AlertButton::new("No").role(ButtonRole::Default));
            show_alert(options, |_| say("answered"));
        }
        _ => {
            let (left, top, right, bottom) = service.text_rect()?;
            return Ok(format!("{left} {top} {right} {bottom}"));
        }
    }
    Ok("done".into())
}

/// A busy program: every cell of the screen another one, sixty times a second, then
/// a screen that scrolls as fast. What a turn of the app waits is what it costs.
pub fn flood() {
    window_with(
        |grid| {
            interval(5, || {
                static LAST: Mutex<Option<Instant>> = Mutex::new(None);
                let now = Instant::now();
                if let Some(last) = LAST.lock().unwrap().replace(now) {
                    let waited = (now - last).as_micros() as u32;
                    LONGEST.fetch_max(waited, Ordering::SeqCst);
                    TURNS.fetch_add(1, Ordering::SeqCst);
                }
            })
            .detach();
            grid
        },
        |d| {
            print(0..100);
            d.settle();
            let measure = |what: &str, act: &dyn Fn(usize)| {
                TURNS.store(0, Ordering::SeqCst);
                LONGEST.store(0, Ordering::SeqCst);
                let (start, before) = (Instant::now(), desk::private_mb());
                let mut n = 0;
                while start.elapsed() < Duration::from_secs(8) {
                    act(n);
                    n += 1;
                    std::thread::sleep(Duration::from_millis(16));
                }
                let (turns, longest) =
                    (TURNS.load(Ordering::SeqCst), LONGEST.load(Ordering::SeqCst));
                let after = desk::private_mb();
                println!(
                    "MEASURED {what}: {n} frames, {turns} turns of 5 ms, the longest {} ms, \
                     {before} to {after} MB",
                    f64::from(longest) / 1000.0
                );
                check(what, turns > 100 && longest < 500_000, (turns, longest));
            };
            measure("every cell changes", &|n| {
                sender().update(|frame| {
                    let size = frame.size();
                    let style = CellStyle::new().foreground(Ansi::Green);
                    for row in 0..size.rows {
                        let line: String = (0..size.columns)
                            .map(|c| (b'!' + ((n + usize::from(row + c)) % 90) as u8) as char)
                            .collect();
                        frame.put(row, 0, &line, style);
                    }
                })
            });
            measure("it scrolls", &|n| print(n..n + 1));
        },
    );
}

static TURNS: AtomicU32 = AtomicU32::new(0);
static LONGEST: AtomicU32 = AtomicU32::new(0);

/// The commands of the Edit menu, picked with the mouse. The program in the grid
/// hears of a paste alone.
pub fn edits() {
    let handle = CellGridHandle::new();
    *SENDER.lock().unwrap() = Some(handle.sender());
    let ui = move || {
        let grid = CellGrid::new(&handle).label("console").on_input(|input| {
            if !matches!(input, CellInput::Pointer(_)) {
                say(format!("{input:?}"));
            }
        });
        let grid = grid.flex_grow(1.0);
        Column::new().padding(20.0).child(grid).into()
    };
    let window = Window::new("Content", ui).size(460.0, 420.0);
    let app = App::new().menu_bar(menu_cases::edit_bar).window(window);
    let done = run(app, WinUiBackend::new(), |d| {
        print(0..3);
        let r = d.grid_place();
        let at = d.mark();
        desk::click(POINT {
            x: (r.left + r.right) / 2,
            y: (r.top + r.bottom) / 2,
        });
        d.told("a press brings the focus", at, &["Focus(true)"]);
        let at = d.mark();
        menu_cases::choose(d, 6);
        let all = copied(|| menu_cases::choose(d, 3));
        check("all of it is copied", all.contains("line 2"), &all);
        for nth in [1, 2, 5] {
            menu_cases::choose(d, nth);
        }
        check("the rest copies nothing", desk::clipboard() == all, ());
        desk::set_clipboard("from elsewhere").unwrap();
        menu_cases::choose(d, 4);
        d.settle();
        let mut said = d.since(at);
        said.retain(|line| !line.starts_with("Focus"));
        check("it pastes", said == ["Paste(\"from elsewhere\")"], said);
    });
    check("the app ends well", done.is_ok(), done);
}

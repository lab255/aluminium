//! The core's diff against the independent applier (`WAVE6.md` §6.9):
//! appendix B's vectors, and 10,000 random frames drained at random
//! moments, where applying the patches gives the screen's viewport.

use super::diff::{Differ, ViewState};
use super::patch::{Cell as VCell, CellGridState, Received};
use super::screen::{Content, Screen, WideText};
use crate::protocol::{
    Ansi, CellColor, CellCursor, CellPaint, CellPatch, CellRun, CellShift, CellStyle, CursorPatch,
    Rgba, RunShape, PAINT_FIRST_FREE,
};
use std::collections::HashMap;

/// Gives each style its own colour, so a paint names one style; `shade`
/// changes every colour, as a theme change does.
#[derive(Default)]
struct Resolver {
    colors: HashMap<String, u32>,
    shade: u8,
}

impl Resolver {
    fn paint(&mut self, style: &CellStyle) -> CellPaint {
        let n = self.colors.len() as u32;
        let n = *self.colors.entry(format!("{style:?}")).or_insert(n);
        CellPaint::new(Rgba::rgb(n as u8, (n >> 8) as u8, self.shade))
    }

    fn reserved(&self) -> [CellPaint; 4] {
        [0, 1, 2, 3].map(|i| CellPaint::new(Rgba::rgb(i, 255, self.shade)))
    }
}

/// A screen, the core's diff and a backend's viewport.
struct Harness {
    screen: Screen,
    differ: Differ,
    backend: CellGridState,
    resolver: Resolver,
    /// `None`: the view follows the end.
    top: Option<u64>,
    patches: Vec<CellPatch>,
}

impl Harness {
    fn new(columns: u16, rows: u16) -> Self {
        Harness {
            screen: Screen::new(columns, rows, 10_000),
            differ: Differ::new(),
            backend: CellGridState::new(),
            resolver: Resolver::default(),
            top: None,
            patches: Vec::new(),
        }
    }

    fn view(&self) -> ViewState {
        let top_line = self.top.unwrap_or(self.screen.screen_line());
        let rows = self.screen.size().1 + 1;
        let cursor = self.screen.cursor().and_then(|mut c| {
            let line = self.screen.screen_line() + c.row as u64;
            let row = line.checked_sub(top_line)?;
            (row < rows as u64).then(|| {
                c.row = row as u16;
                c
            })
        });
        ViewState {
            top_line,
            rows,
            cursor,
            selection: Vec::new(),
            reserved: self.resolver.reserved(),
        }
    }

    /// The UI takes the changes: the patch, applied by the backend.
    fn take(&mut self) -> Option<CellPatch> {
        self.take_with(false)
    }

    fn take_with(&mut self, snapshot: bool) -> Option<CellPatch> {
        let changes = self.screen.take_changes();
        let view = self.view();
        let resolver = &mut self.resolver;
        let Some(patch) = self.differ.diff(
            &self.screen,
            &view,
            &changes.scrolls,
            &mut |s| resolver.paint(s),
            snapshot,
        ) else {
            // Nothing to send: what the backend shows must still be right.
            self.check();
            return None;
        };
        assert_eq!(
            self.backend.receive(&patch),
            Ok(Received::Applied),
            "{patch:#?}"
        );
        self.patches.push(patch.clone());
        self.check();
        Some(patch)
    }

    /// The backend shows exactly the screen's lines from the top line.
    fn check(&mut self) {
        let view = self.view();
        let v = &self.backend.viewport;
        assert_eq!(v.size, (self.screen.size().0, view.rows));
        assert_eq!(v.top_line, view.top_line);
        for r in 0..view.rows {
            let line = self.screen.line(view.top_line + r as u64);
            for c in 0..v.size.0 {
                let (content, style) = match line {
                    Some(line) => {
                        let cell = line.cell(c as usize);
                        let content = match line.content(cell) {
                            // A history line wider than the viewport: the
                            // wide character at its edge is cut to a blank.
                            Content::Wide(_) if c + 1 == v.size.0 => Content::Blank,
                            content => content,
                        };
                        (content, self.screen.styles.get(cell.style))
                    }
                    None => (Content::Blank, CellStyle::new()),
                };
                let expected_paint = if style == CellStyle::new() {
                    view.reserved[0]
                } else {
                    self.resolver.paint(&style)
                };
                let have = v.cell(r, c);
                let ok = match (content, have) {
                    (Content::Blank, VCell::Blank { .. }) => true,
                    (Content::Char(ch), VCell::Text { text, .. }) => *text == ch.to_string(),
                    (Content::Cluster(s), VCell::Text { text, .. }) => text == s,
                    (Content::Wide(WideText::Char(ch)), VCell::Wide { text, .. }) => {
                        *text == ch.to_string()
                    }
                    (Content::Wide(WideText::Cluster(s)), VCell::Wide { text, .. }) => text == s,
                    (Content::Trail, VCell::Trail { .. }) => true,
                    _ => false,
                };
                assert!(ok, "row {r} column {c}: {content:?} shown as {have:?}");
                assert_eq!(
                    v.paints[&have.paint()],
                    expected_paint,
                    "row {r} column {c}: paint {}",
                    have.paint()
                );
            }
        }
        assert_eq!(v.cursor, view.cursor.map(|c| with_wide(c, v)));
    }

    fn put(&mut self, row: u16, column: u16, text: &str) {
        self.screen.put(row, column, text, &CellStyle::new());
    }

    fn rows(&self) -> Vec<String> {
        self.backend
            .viewport
            .rows_text()
            .into_iter()
            .map(|r| r.replace(' ', "·"))
            .collect()
    }
}

fn with_wide(mut c: CellCursor, v: &super::patch::CellViewport) -> CellCursor {
    c.wide = matches!(v.cell(c.row, c.column), VCell::Wide { .. });
    c
}

fn run(row: u16, column: u16, columns: u16, text: &str) -> CellRun {
    CellRun::new(row, column, columns, text, RunShape::Single, 0)
}

/// B1's "before": 4 × 3 at line 10 showing `a`, `b`, `c`.
fn before_b1() -> Harness {
    let mut h = Harness::new(4, 3);
    for i in 0..10 {
        h.put(0, 0, &format!("h{i}"));
        h.screen.scroll(0, 3, 1);
    }
    h.screen.clear_all();
    for (r, t) in ["a", "b", "c"].iter().enumerate() {
        h.put(r as u16, 0, t);
    }
    h.take().expect("the first patch");
    assert_eq!(h.backend.viewport.top_line, 10);
    assert_eq!(h.rows(), ["a···", "b···", "c···", "····"]);
    h
}

#[test]
fn b1_write_scroll_write() {
    let mut h = before_b1();
    let base = h.backend.viewport.revision;
    h.put(2, 0, "A");
    h.screen.scroll(0, 3, 1);
    h.put(2, 0, "B");
    let p = h.take().unwrap();
    assert_eq!((p.base, p.top_line), (base, 11));
    assert_eq!(p.revision, base.unwrap() + 1);
    assert_eq!(p.shift.map(|s| s.by), Some(1));
    assert_eq!(p.runs, [run(1, 0, 1, "A"), run(2, 0, 1, "B")]);
    assert_eq!(h.rows(), ["b···", "A···", "B···", "····"]);
    assert_eq!(h.screen.line(10).unwrap().text(), "a");
}

#[test]
fn b2_a_jump_into_history() {
    let mut h = before_b1();
    h.put(2, 0, "A");
    h.screen.scroll(0, 3, 1);
    h.put(2, 0, "B");
    h.take();
    h.top = Some(3);
    let p = h.take().unwrap();
    assert_eq!((p.top_line, p.shift), (3, None));
    assert_eq!(
        p.runs[..3],
        [run(0, 0, 2, "h3"), run(1, 0, 2, "h4"), run(2, 0, 2, "h5")]
    );
    assert_eq!(p.cursor, CursorPatch::Unchanged, "no cursor was shown");
    // The program writes on its screen, below the viewport.
    h.put(0, 0, "zz");
    h.screen.scroll(0, 3, 1);
    let p = h.take().unwrap();
    assert!(p.runs.is_empty() && p.shift.is_none() && p.paints.is_empty());
    assert_eq!(p.history.end_line, 15);
}

#[test]
fn b2_the_cursor_hides_when_its_line_leaves_the_view() {
    let mut h = before_b1();
    h.screen.set_cursor(Some(CellCursor::new(2, 1)));
    let p = h.take().unwrap();
    assert!(matches!(p.cursor, CursorPatch::At(c) if (c.row, c.column) == (2, 1)));
    h.top = Some(3);
    let p = h.take().unwrap();
    assert_eq!(p.cursor, CursorPatch::Hidden);
}

#[test]
fn b3_resize() {
    let mut h = before_b1();
    h.put(2, 0, "A");
    h.screen.scroll(0, 3, 1);
    h.put(2, 0, "B");
    h.take();
    h.screen.resize(5, 2);
    h.put(1, 4, "x");
    h.screen.set_cursor(Some(CellCursor::new(1, 4)));
    let p = h.take().unwrap();
    assert_eq!((p.base, p.size, p.top_line), (None, (5, 3), 12));
    assert_eq!(
        p.runs,
        [run(0, 0, 1, "A"), run(1, 0, 1, "B"), run(1, 4, 1, "x")]
    );
    assert!(matches!(p.cursor, CursorPatch::At(c) if (c.row, c.column) == (1, 4)));
    assert_eq!(p.selection, Some(Vec::new()));
    let ids: Vec<u32> = p.paints.iter().map(|(i, _)| *i).collect();
    assert_eq!(ids, [0, 1, 2, 3]);
    assert_eq!(h.rows(), ["A····", "B···x", "·····"]);
    assert_eq!(h.screen.line(11).unwrap().text(), "b");
}

#[test]
fn b4_narrow_over_wide() {
    let start = || {
        let mut h = Harness::new(4, 1);
        h.put(0, 0, "世x");
        h.take();
        h
    };
    let edit = |text: &str, column: u16| {
        let mut h = start();
        h.put(0, column, text);
        let p = h.take().unwrap();
        (p.runs, h.rows()[0].clone())
    };
    assert_eq!(edit("n", 0), (vec![run(0, 0, 2, "n")], "n·x·".into()));
    assert_eq!(edit("m", 1), (vec![run(0, 0, 2, " m")], "·mx·".into()));
    let cluster = CellRun::new(0, 0, 2, "e\u{301}", RunShape::Cluster { occupied: 1 }, 0);
    assert_eq!(edit("e\u{301}", 0), (vec![cluster], "e\u{301}·x·".into()));
    let wide = CellRun::new(0, 2, 2, "界", RunShape::Wide, 0);
    assert_eq!(edit("界", 2), (vec![wide], "世界".into()));
}

#[test]
fn b4_a_paint_change_inside_a_wide_character_clears_first() {
    let mut h = Harness::new(4, 1);
    h.put(0, 0, "世x");
    h.take();
    let green = CellStyle::new().foreground(Ansi::Green);
    h.screen.put(0, 1, "m", &green);
    let p = h.take().unwrap();
    // A blank in paint 0, then `m` in green: the edge between them is
    // inside the delivered `世`, so the range is cleared by one run first.
    assert_eq!(p.runs[0], run(0, 0, 2, ""));
    assert_eq!(h.rows()[0], "·mx·");
}

#[test]
fn b5_theme_change_and_a_reused_paint_id() {
    let mut h = Harness::new(4, 1);
    for _ in 0..50 {
        h.screen.scroll(0, 1, 1);
    }
    let green = CellStyle::new().foreground(Ansi::Green);
    let red = CellStyle::new().foreground(Ansi::Red);
    h.screen.put(0, 0, "ok", &green);
    let p = h.take().unwrap();
    assert_eq!(p.top_line, 50);
    let green_paint = h.resolver.paint(&green);
    assert!(p.paints.contains(&(4, green_paint)));
    // The theme changes: the paints again, no runs.
    h.resolver.shade = 9;
    h.differ.forget_paints();
    let p = h.take().unwrap();
    let ids: Vec<u32> = p.paints.iter().map(|(i, _)| *i).collect();
    assert_eq!(ids, [0, 1, 2, 3, 4]);
    assert!(p.runs.is_empty());
    let green_paint = h.resolver.paint(&green);
    // The row scrolls into history, and `no` in red replaces it.
    h.screen.scroll(0, 1, 1);
    h.screen.put(0, 0, "no", &red);
    let p = h.take().unwrap();
    assert_eq!(p.top_line, 51);
    assert_eq!(p.paints, [(4, h.resolver.paint(&red))]);
    assert_eq!(p.runs, [CellRun::new(0, 0, 2, "no", RunShape::Single, 4)]);
    // Back to line 50: the history kept the style, not the id.
    h.top = Some(50);
    let p = h.take().unwrap();
    // Appendix B leaves out the extra row for scrolling by pixels; here it
    // shows line 51, so red keeps 4 and green takes the next free id.
    assert_eq!(p.paints, [(5, green_paint)]);
    assert_eq!(p.runs[0], CellRun::new(0, 0, 2, "ok", RunShape::Single, 5));
    // A style that keeps its id is not sent again.
    h.top = None;
    h.screen.scroll(0, 1, 1);
    h.screen.put(0, 0, "ok", &green);
    let p = h.take().unwrap();
    assert_eq!(p.top_line, 52);
    assert!(p.paints.is_empty(), "{:?}", p.paints);
    // Row 0 shows green `ok` already; only the red row is cleared.
    assert_eq!(p.runs, [run(1, 0, 2, "")]);
    // Two rows: a snapshot with both.
    h.top = None;
    h.screen.resize(4, 2);
    h.top = Some(50);
    let p = h.take().unwrap();
    assert_eq!(p.base, None);
    assert!(p.paints.contains(&(4, green_paint)));
    assert!(p.paints.contains(&(5, h.resolver.paint(&red))));
}

#[test]
fn b6_a_snapshot_of_a_delivered_viewport_keeps_its_revision() {
    let mut h = Harness::new(4, 1);
    h.put(0, 0, "a");
    let first = h.take().unwrap().revision;
    h.backend = CellGridState::new();
    let p = h.take_with(true).unwrap();
    assert_eq!((p.revision, p.base), (first, None));
    // With something new, the snapshot is of a new revision.
    h.put(0, 1, "b");
    h.backend = CellGridState::new();
    let p = h.take_with(true).unwrap();
    assert_eq!((p.revision, p.base), (first + 1, None));
    h.put(0, 2, "c");
    assert_eq!(h.take().unwrap().base, Some(first + 1));
}

/// Scrolling between identical rows changes no cell, but the backend
/// must still learn the new top line.
#[test]
fn scrolling_between_identical_rows_moves_the_top_line() {
    let mut h = Harness::new(4, 1);
    for _ in 0..3 {
        h.screen.scroll(0, 1, 1);
    }
    h.screen.set_cursor(None);
    h.take_with(true);
    assert_eq!(h.backend.viewport.top_line, 3);
    h.top = Some(0);
    h.take();
    assert_eq!(h.backend.viewport.top_line, 0);
}

#[test]
fn nothing_changed_sends_nothing() {
    let mut h = Harness::new(4, 2);
    h.put(0, 0, "a");
    h.take();
    assert!(h.take().is_none());
    // Writing what is there already changes nothing either.
    h.put(0, 0, "a");
    assert!(h.take().is_none());
}

#[test]
fn a_region_scroll_keeps_the_status_line() {
    let mut h = Harness::new(10, 5);
    for r in 0..4 {
        h.put(r, 0, &format!("line {r}"));
    }
    h.put(4, 0, "status");
    h.take();
    // Lines 1 to 3 move up within rows 1..4; row 4 stays.
    h.screen.scroll(1, 4, 1);
    h.put(3, 0, "new");
    let p = h.take().unwrap();
    assert_eq!(p.shift, Some(CellShift::new(1, 4, 1)));
    assert_eq!(p.runs.len(), 1, "{:?}", p.runs);
}

#[test]
fn wide_and_combining_characters_at_the_right_edge() {
    let mut h = Harness::new(5, 2);
    h.put(0, 0, "abcd世");
    h.put(1, 3, "e\u{301}e\u{301}x");
    h.take();
    assert_eq!(h.rows()[..2], ["abcd·", "···e\u{301}e\u{301}"]);
    h.put(0, 3, "界");
    h.take();
    assert_eq!(h.rows()[0], "abc界");
    // A narrow letter over the trail at the edge.
    h.put(0, 4, "z");
    h.take();
    assert_eq!(h.rows()[0], "abc·z");
}

/// xorshift64: deterministic, so a failure names its seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

const SAMPLES: &[&str] = &[
    "a",
    "bc",
    "def ",
    "  ",
    "世",
    "界x",
    "e\u{301}",
    "👍🏽",
    "─┼─",
    "x世y",
    "\u{3000}",
    "ok",
];

fn random_style(rng: &mut Rng) -> CellStyle {
    let mut s = CellStyle::new();
    match rng.below(6) {
        0 => {}
        1 => s = s.foreground(Ansi::ALL[rng.below(16) as usize]),
        2 => s = s.background(CellColor::Indexed(rng.below(256) as u8)),
        3 => s.bold = true,
        4 => s = s.foreground(Rgba::rgb(rng.below(4) as u8 * 60, 0, 0)),
        _ => s.inverse = true,
    }
    s
}

/// One random edit of the screen, or of the view.
fn random_edit(h: &mut Harness, rng: &mut Rng) {
    let (columns, rows) = h.screen.size();
    match rng.below(20) {
        0..=8 => {
            let text = SAMPLES[rng.below(SAMPLES.len() as u64) as usize];
            let style = random_style(rng);
            h.screen.put(
                rng.below(rows as u64) as u16,
                rng.below(columns as u64) as u16,
                text,
                &style,
            );
        }
        9 | 10 => {
            let first = rng.below(columns as u64) as u16;
            let end = first + rng.below((columns - first) as u64 + 1) as u16;
            h.screen.clear(rng.below(rows as u64) as u16, first, end);
        }
        11 | 12 => {
            let top = if rng.below(2) == 0 {
                0
            } else {
                rng.below(rows as u64) as u16
            };
            let bottom = top + 1 + rng.below((rows - top) as u64) as u16;
            let by = rng.below(5) as i32 - 2;
            h.screen.scroll(top, bottom, by);
        }
        13 => {
            let cursor = (rng.below(4) != 0).then(|| {
                CellCursor::new(
                    rng.below(rows as u64) as u16,
                    rng.below(columns as u64) as u16,
                )
            });
            h.screen.set_cursor(cursor);
        }
        14 => {
            if rng.below(8) == 0 {
                h.screen
                    .resize(2 + rng.below(10) as u16, 1 + rng.below(6) as u16);
            }
        }
        15 => {
            // The user scrolls the history, or back to the end.
            h.top = match rng.below(3) {
                0 => None,
                _ => {
                    let first = h.screen.first_line();
                    let span = h.screen.end_line() - first;
                    Some(first + rng.below(span))
                }
            };
        }
        16 => {
            if rng.below(10) == 0 {
                h.resolver.shade = h.resolver.shade.wrapping_add(1);
                h.differ.forget_paints();
            }
        }
        17 => {
            if rng.below(20) == 0 {
                h.screen.clear_all();
            }
        }
        _ => {
            if rng.below(30) == 0 {
                // The backend lost its viewport: a snapshot.
                h.backend = CellGridState::new();
                h.take_with(true);
            }
        }
    }
}

#[test]
fn ten_thousand_random_frames_drained_at_random_moments() {
    let seeds = [
        1u64,
        0x9e37_79b9_7f4a_7c15,
        42,
        7,
        0xdead_beef,
        0x0123_4567_89ab_cdef,
        99,
        2026,
        0xfeed_f00d,
        31_337,
    ];
    for seed in seeds {
        let mut rng = Rng(seed);
        let mut h = Harness::new(8, 4);
        h.screen.set_history_cap(30);
        h.take_with(true);
        for frame in 0..10_000 {
            for _ in 0..rng.below(6) {
                random_edit(&mut h, &mut rng);
            }
            // Drained at a random moment: sometimes several frames at once.
            if rng.below(3) != 0 {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| h.take()));
                if let Err(e) = result {
                    panic!("seed {seed:#x}, frame {frame}: {e:?}");
                }
            }
        }
        h.take();
        // Paint ids stay small: at most what one viewport can use.
        let cells = 8 * 5;
        assert!(
            h.backend.viewport.paints.len() <= cells + PAINT_FIRST_FREE as usize,
            "{} paints",
            h.backend.viewport.paints.len()
        );
    }
}

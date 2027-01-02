//! `Scroll` in the real content, for `content_probe`: `scroll` (wheel, keys,
//! the app's wish to see a widget, a view in a view, hiding, fewer rows),
//! `scroll-start` (a wish in the first turn), `scroll-focus` (the focus that
//! the app gives, and Tab) and `scroll-field` (a field that gets the focus).

use std::sync::atomic::AtomicBool;

use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_NEXT};

use super::*;

/// The app shows "row 20" (1), "row 0" (2), "in 9" of the inner view (3),
/// takes all rows but five (4), hides the view (5), or adds a view at the end
/// and shows the last of it, then "row 0" (6). It gives the focus to "row 20"
/// (7), "row 18" (8), "in 9" (9) or "row 0" (10).
static WISH: AtomicU32 = AtomicU32::new(0);
/// Whether the kit draws the rows.
static DRAWN: AtomicBool = AtomicBool::new(false);

const ROWS: usize = 30;
/// A row with the space under it, and the view, in points.
const STEP: f64 = 40.0;
const VIEW: f64 = 200.0;

fn row(prefix: &'static str, i: usize, handle: Option<FocusHandle>) -> View {
    let name = format!("{prefix} {i}");
    let (clicked, focused) = (name.clone(), name.clone());
    let row = Button::new(name.clone())
        .control_style(match DRAWN.load(Ordering::SeqCst) {
            true => ControlStyle::Themed,
            false => ControlStyle::Native,
        })
        .height(32.0)
        .on_click(move || say(format!("clicked {clicked}")))
        .on_focus(move |on| say(format!("focus {focused} {on}")))
        .test_id(name);
    match handle {
        Some(handle) => row.focus_handle(&handle).into(),
        None => row.into(),
    }
}

fn view(at_start: bool) -> View {
    let [first, near, far, inner] = [(); 4].map(|()| FocusHandle::new());
    let few = signal(false);
    let more = signal(false);
    let late = FocusHandle::new();
    let gone = signal(false);
    {
        let (first, far, inner) = (first.clone(), far.clone(), inner.clone());
        let (near, late) = (near.clone(), late.clone());
        // The first turn comes before XAML has loaded the view.
        interval(if at_start { 1 } else { 30 }, move || {
            let what = WISH.swap(0, Ordering::SeqCst);
            match what {
                0 => return,
                1 => far.scroll_to_visible(),
                2 => first.scroll_to_visible(),
                3 => inner.scroll_to_visible(),
                4 => few.set(true),
                6 => {
                    more.set(true);
                    late.scroll_to_visible();
                    first.scroll_to_visible();
                }
                7 => far.focus(),
                8 => near.focus(),
                9 => inner.focus(),
                10 => first.focus(),
                _ => gone.set(true),
            }
            say(format!("wish {what}"));
        })
        .detach();
    }
    let rows = move || match few.get() {
        true => (0..5).collect(),
        false => (0..ROWS).collect::<Vec<_>>(),
    };
    let list = list_keyed(
        rows,
        |i| *i,
        move |_, i| {
            let handle = match i {
                0 => Some(first.clone()),
                18 => Some(near.clone()),
                20 => Some(far.clone()),
                _ => None,
            };
            let row = row("row", *i, handle);
            Column::new().height(STEP as f32).child(row).into()
        },
    );
    let mut nested = Column::new().spacing(8.0);
    for i in 0..10 {
        nested = nested.child(row("in", i, (i == 9).then(|| inner.clone())));
    }
    let content = Column::new()
        .spacing(8.0)
        .child(list)
        .child(
            Column::new()
                .height(120.0)
                .child(Scroll::new(nested).test_id("inner")),
        )
        .child(list_keyed(
            move || match more.get() {
                true => vec![()],
                false => vec![],
            },
            |_| 0,
            move |_, _| {
                let mut rows = Column::new().spacing(8.0);
                for i in 0..10 {
                    rows = rows.child(row("late", i, (i == 9).then(|| late.clone())));
                }
                let rows = Scroll::new(rows).test_id("late");
                Column::new().height(120.0).child(rows).into()
            },
        ))
        .child(plain("Go").role(ButtonRole::Default));
    Column::new()
        .padding(20.0)
        .spacing(10.0)
        .child(plain("top"))
        .child(
            Column::new()
                .height(VIEW as f32)
                .hidden(move || gone.get())
                .child(Scroll::new(content).test_id("view")),
        )
        .child(plain("last"))
        .into()
}

impl Driver {
    pub(super) fn scale(&self) -> f64 {
        // SAFETY: a plain query.
        f64::from(unsafe { GetDpiForWindow(self.hwnd) }) / 96.0
    }

    /// How far `id` begins and ends under the top of `view`, in points.
    /// UI Automation cuts what the view cuts.
    fn within(&self, id: &str, view: &str) -> (f64, f64) {
        let (r, v) = (self.rect(id), self.rect(view));
        let points = |y: i32| f64::from(y - v.top) / self.scale();
        (points(r.top), points(r.bottom))
    }

    fn stands_at(&self, what: &str, id: &str, view: &str, want: (f64, f64)) {
        let near = |a: f64, b: f64| (a - b).abs() <= 1.01;
        let mut now = (0.0, 0.0);
        let good = wait(|| {
            now = self.within(id, view);
            near(now.0, want.0) && near(now.1, want.1)
        });
        check(what, good, now);
    }

    fn wish(&self, what: u32) {
        let at = self.mark();
        WISH.store(what, Ordering::SeqCst);
        let line = format!("wish {what}");
        self.until("the app wishes", || self.since(at).contains(&line));
    }

    /// Wait for `id` to stand: it was in one place ten times.
    pub(super) fn is_still(&self, id: &str) {
        let (mut last, mut same) = (self.rect(id), 0);
        let stands = wait(|| {
            let now = self.rect(id);
            same = if now == last { same + 1 } else { 0 };
            last = now;
            same == 10
        });
        check("it stands", stands, last);
    }

    /// Turn the wheel in the middle of `id`, `right` points from its right edge.
    pub(super) fn wheel(&self, id: &str, right: f64, notches: i32) {
        let r = self.rect(id);
        let x = r.right - (right * self.scale()) as i32;
        let y = (r.top + r.bottom) / 2;
        desk::wheel(POINT { x, y }, notches);
    }
}

pub fn scroll() {
    drive(false, |d| {
        d.stands_at("the first row", "row 0", "view", (0.0, 32.0));
        let (r, v) = (d.rect("row 0"), d.rect("view"));
        let clear = f64::from(v.right - r.right) / d.scale();
        println!("CLEAR {clear} {r:?} {v:?}");
        let height = f64::from(v.bottom - v.top) / d.scale();
        check("the view", (height - VIEW).abs() <= 1.0, height);
        let _ = desk::capture_screen("scroll.bmp");

        // The app wishes to see a row: the least way.
        d.wish(1);
        d.stands_at("row 20 at the bottom", "row 20", "view", (168.0, 200.0));
        d.wish(1);
        d.stands_at("it is there already", "row 20", "view", (168.0, 200.0));
        d.stands_at(
            "a row above it",
            "row 17",
            "view",
            (168.0 - 3.0 * STEP, 200.0 - 3.0 * STEP),
        );
        let at = d.mark();
        d.click("row 18");
        d.told(
            "a click on a row in view",
            at,
            &["focus row 18 true", "clicked row 18"],
        );
        d.stands_at(
            "the click scrolls nothing",
            "row 20",
            "view",
            (168.0, 200.0),
        );
        d.wish(2);
        d.stands_at("row 0 at the top", "row 0", "view", (0.0, 32.0));

        // The view in the view: both.
        d.wish(3);
        d.stands_at("the last in the inner view", "in 9", "inner", (88.0, 120.0));
        d.stands_at("and that in the outer one", "in 9", "view", (168.0, 200.0));
        d.wish(2);
        d.stands_at("back to the top", "row 0", "view", (0.0, 32.0));

        // Two wishes, the first for a view that is not loaded yet: the later one
        // wins where both move the same.
        d.wish(1);
        d.stands_at("down again", "row 20", "view", (168.0, 200.0));
        d.wish(6);
        d.stands_at("the later wish wins", "row 0", "view", (0.0, 32.0));
        d.settle();
        d.stands_at("and stays", "row 0", "view", (0.0, 32.0));
        let view: IUIAutomationScrollPattern = d.pattern("view", UIA_ScrollPatternId);
        // SAFETY: a UI Automation client.
        let done = unsafe { view.SetScrollPercent(UIA_ScrollPatternNoScroll, 100.0) };
        check("to the end", done.is_ok(), done);
        d.stands_at(
            "the earlier one in its own view",
            "late 9",
            "late",
            (88.0, 120.0),
        );
        d.wish(2);
        d.stands_at("the top after it", "row 0", "view", (0.0, 32.0));

        // The wheel, on a row and between two.
        d.wheel("view", 60.0, 1);
        d.until("the wheel scrolls", || {
            d.within("row 4", "view").0 < 4.0 * STEP - 20.0
        });
        d.wish(2);
        d.stands_at("the top again", "row 0", "view", (0.0, 32.0));
        let r = d.rect("row 2");
        let y = r.bottom + (4.0 * d.scale()) as i32;
        desk::wheel(POINT { x: r.left + 20, y }, 1);
        d.until("between two rows as well", || {
            d.within("row 4", "view").0 < 4.0 * STEP - 20.0
        });
        d.is_still("row 4");
        d.wish(2);
        d.stands_at("the top once more", "row 0", "view", (0.0, 32.0));

        // Keys. Tab brings what gets the focus into view.
        d.focus("top");
        d.settle();
        for _ in 0..7 {
            d.key(VK_TAB);
        }
        d.until("Tab goes in", || d.focused() == "row 6");
        d.settle();
        let (top, bottom) = d.within("row 6", "view");
        check(
            "and shows it whole",
            top >= -1.0 && bottom <= VIEW + 1.0 && bottom - top > 30.0,
            (top, bottom),
        );
        let at = d.mark();
        d.key(VK_RETURN);
        d.told("Return is the row's", at, &["clicked row 6"]);
        let before = d.within("row 6", "view");
        d.key(VK_NEXT);
        d.settle();
        println!(
            "PAGE DOWN {before:?} -> {:?} {}",
            d.within("row 6", "view"),
            d.focused()
        );
        d.key(VK_DOWN);
        d.settle();
        println!("DOWN -> {:?} {}", d.within("row 6", "view"), d.focused());

        // Return where nothing has it: the default button's, also out of view.
        d.click("last");
        let at = d.mark();
        d.wish(4);
        d.stands_at("fewer rows: no empty end", "Go", "view", (168.0, 200.0));
        println!("SAID {:?}", d.since(at));
        d.click("Go");
        d.settle();
        let at = d.mark();
        d.wish(5);
        d.told("hidden: the focus goes", at, &["wish 5", "focus Go false"]);
        let at = d.mark();
        d.key(VK_RETURN);
        d.told("no default button then", at, &[]);
        d.key(VK_TAB);
        d.told("Tab starts over", at, &["focus top true"]);
        d.key(VK_TAB);
        d.told(
            "and passes it",
            at,
            &["focus top true", "focus top false", "focus last true"],
        );
        d.print();
    });
}

/// A field that gets the focus from the app, or by Tab, is shown: after the
/// app's wish at the edge, no further than it takes.
pub fn field() {
    fn view() -> View {
        let handles = [(); 4].map(|()| FocusHandle::new());
        let asked = handles.clone();
        interval(30, move || match WISH.swap(0, Ordering::SeqCst) {
            0 => {}
            what => {
                let it = &asked[what as usize - 1];
                it.focus();
                // The two buttons, at the ends.
                if what > 2 {
                    it.scroll_to_visible();
                }
            }
        })
        .detach();
        let [plain_field, secret, first, end] = handles;
        let space = || Column::new().height(300.0);
        let style = ControlStyle::Native;
        let button = |name: &'static str, handle: &FocusHandle| {
            let button = plain(name).height(32.0).focus_handle(handle);
            Column::new().height(40.0).child(button)
        };
        let rows = Column::new()
            .child(button("first", &first))
            .child(space())
            .child(
                TextInput::new()
                    .control_style(style)
                    .height(32.0)
                    .focus_handle(&plain_field)
                    .test_id("field"),
            )
            .child(space())
            .child(
                SecureInput::new()
                    .control_style(style)
                    .height(32.0)
                    .focus_handle(&secret)
                    .test_id("secret"),
            )
            .child(space())
            .child(button("end", &end));
        Column::new()
            .padding(20.0)
            .child(
                Column::new()
                    .height(VIEW as f32)
                    .child(Scroll::new(rows).test_id("view")),
            )
            .into()
    }
    let window = Window::new("Content", view).size(320.0, 300.0);
    let done = run(App::new().window(window), WinUiBackend::new(), |d| {
        let edges = [("down", (168.0, 200.0)), ("up", (0.0, 32.0))];
        d.stands_at("the top", "first", "view", (0.0, 32.0));
        for (way, want) in edges {
            for (what, id) in [(1, "field"), (2, "secret")] {
                // From where it is out of view on the other side.
                let (wish, from) = match way {
                    "down" => (3, "first"),
                    _ => (4, "end"),
                };
                WISH.store(wish, Ordering::SeqCst);
                d.until(from, || d.focused() == from);
                d.is_still(from);
                WISH.store(what, Ordering::SeqCst);
                d.until("the field has the focus", || d.focused() == id);
                d.stands_at(&format!("{id}, {way}"), id, "view", want);
                d.is_still(id);
                d.stands_at(&format!("{id}, {way}, and stays"), id, "view", want);
            }
        }
        WISH.store(3, Ordering::SeqCst);
        d.until("the first", || d.focused() == "first");
        d.is_still("first");
        d.key(VK_TAB);
        d.until("Tab goes to the field", || d.focused() == "field");
        d.is_still("field");
        let (top, bottom) = d.within("field", "view");
        let whole = top >= -1.0 && bottom <= VIEW + 1.0 && bottom - top > 30.0;
        check("Tab shows it whole", whole, (top, bottom));
    });
    check("the app ends well", done.is_ok(), done);
}

/// A field that is wider than the view, which scrolls up and down only: it is shown
/// from top to bottom, and does not go sideways as one types at its far end.
pub fn wide_field() {
    fn view() -> View {
        let handle = FocusHandle::new();
        let asked = handle.clone();
        interval(30, move || {
            if WISH.swap(0, Ordering::SeqCst) != 0 {
                asked.focus();
            }
        })
        .detach();
        let field = TextInput::new()
            .control_style(ControlStyle::Native)
            .width(600.0)
            .height(32.0)
            .focus_handle(&handle)
            .test_id("field");
        let rows = Column::new()
            .child(plain("first").height(32.0))
            .child(Column::new().height(300.0))
            .child(field)
            .child(Column::new().height(300.0));
        let view = Column::new()
            .height(VIEW as f32)
            .child(Scroll::new(rows).test_id("view"));
        Column::new().padding(20.0).child(view).into()
    }
    let window = Window::new("Content", view).size(320.0, 300.0);
    let done = run(App::new().window(window), WinUiBackend::new(), |d| {
        d.stands_at("the top", "first", "view", (0.0, 32.0));
        WISH.store(1, Ordering::SeqCst);
        d.until("the field has the focus", || d.focused() == "field");
        d.is_still("field");
        let is_shown = |what: &str| {
            let (top, bottom) = d.within("field", "view");
            check(what, top >= -1.0 && bottom <= VIEW + 1.0, (top, bottom));
        };
        is_shown("from top to bottom");
        let left = || d.rect("field").left - d.rect("view").left;
        check("from its left edge", left().abs() <= 1, left());
        desk::type_text(&"m".repeat(50));
        d.is_still("field");
        is_shown("and while one types");
        check("nothing goes sideways", left().abs() <= 1, left());
    });
    check("the app ends well", done.is_ok(), done);
}

/// The app wishes to see a row as soon as there is one.
pub fn at_start() {
    WISH.store(1, Ordering::SeqCst);
    drive(true, |d| {
        d.stands_at("row 20 at the bottom", "row 20", "view", (168.0, 200.0));
        let _ = desk::capture_screen("start.bmp");
    });
}

/// The app gives the focus to what is out of sight, drawn or not, and to what is
/// in view already; Tab after it.
pub fn focus() {
    for drawn in [false, true] {
        println!("DRAWN {drawn}");
        DRAWN.store(drawn, Ordering::SeqCst);
        drive(false, |d| {
            let goes = |wish: u32, to: &str| {
                let at = d.mark();
                d.wish(wish);
                let line = format!("focus {to} true");
                d.until("it has the focus", || d.since(at).contains(&line));
                d.settle();
            };
            d.stands_at("the first row", "row 0", "view", (0.0, 32.0));
            goes(7, "row 20");
            d.stands_at("a row below is shown", "row 20", "view", (168.0, 200.0));
            goes(8, "row 18");
            d.stands_at(
                "one in view scrolls nothing",
                "row 20",
                "view",
                (168.0, 200.0),
            );
            goes(10, "row 0");
            d.stands_at("a row above is shown", "row 0", "view", (0.0, 32.0));
            goes(9, "in 9");
            d.stands_at("in the inner view", "in 9", "inner", (88.0, 120.0));
            d.stands_at("and in the outer one", "in 9", "view", (168.0, 200.0));
            goes(10, "row 0");
            for _ in 0..6 {
                d.key(VK_TAB);
            }
            d.until("Tab goes on", || d.focused() == "row 6");
            d.settle();
            let (top, bottom) = d.within("row 6", "view");
            check(
                "and shows it whole",
                top >= -1.0 && bottom <= VIEW + 1.0 && bottom - top > 30.0,
                (top, bottom),
            );
        });
    }
}

fn drive(at_start: bool, cases: fn(&Driver)) {
    let window = Window::new("Content", move || view(at_start)).size(320.0, 420.0);
    let done = run(App::new().window(window), WinUiBackend::new(), cases);
    check("the app ends well", done.is_ok(), done);
}

//! `content_probe table…`: the native table, which the backend does not say that it
//! has yet (`WinUiBackend::with_tables`). `table` has rows that are alike and the
//! app that scrolls, adds and removes some, `table-heights` has rows of several
//! heights, `table-list` is a list, `table-fling` counts the frames in which a row
//! shows without its texts, and `table-looks` takes pictures.
//!
//! What shows is read from the blocks that draw it: they are in UI Automation's raw
//! view only.

use std::sync::atomic::{AtomicBool, AtomicUsize};

use aluminium_core::components::content::{
    Activation, BuildRows, Cell, ListSizing, ListStyle, RowHeight, RowsHandle, Separators,
    SortOrder, Table, TableColumn, TableColumnWidth,
};
use aluminium_core::protocol::{ColorValue, Icon, RowAlign};
use aluminium_core::rows::RowStore;
use aluminium_core::theme::Theme;
use aluminium_winui::bindings::CompositionTarget;
use aluminium_winui::kinds::table::{blank, drawn, is_late};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::Pointer::*;

use super::log_cases::Shown;
use super::press_cases::fingers;
use super::*;

/// What the app is to do, by the driver: see [`app_does`].
static ASKED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The frames since [`count`] began, those with a blank row, the most of them in a
/// row, and the most rows that were blank in one.
static FRAMES: AtomicUsize = AtomicUsize::new(0);
static BLANK: AtomicUsize = AtomicUsize::new(0);
static LONGEST: AtomicUsize = AtomicUsize::new(0);
static NOW: AtomicUsize = AtomicUsize::new(0);
static MOST: AtomicUsize = AtomicUsize::new(0);
/// The frames in which the view was behind what the user had scrolled, and the most
/// of them in a row.
static LATE: AtomicUsize = AtomicUsize::new(0);
static LATE_NOW: AtomicUsize = AtomicUsize::new(0);
static LATEST: AtomicUsize = AtomicUsize::new(0);
static DRAWN: AtomicUsize = AtomicUsize::new(0);

/// The app's thread is in a handler: [`Driver::while_busy`].
static BUSY: AtomicBool = AtomicBool::new(false);

#[derive(Clone)]
pub(super) struct State {
    rows: RowStore<u32>,
    handle: RowsHandle<u32>,
    pub(super) chosen: Signal<Vec<u32>>,
    off: Signal<bool>,
}

impl State {
    pub(super) fn new(count: u32) -> Self {
        let state = Self {
            rows: RowStore::new((0..count).collect()),
            handle: RowsHandle::new(),
            chosen: signal(Vec::new()),
            off: signal(false),
        };
        let of = state.clone();
        interval(5, move || {
            let all = std::mem::take(&mut *ASKED.lock().unwrap());
            for what in all {
                app_does(&of, &what);
                say(format!("did {what}"));
            }
        })
        .detach();
        state
    }
}

fn app_does(state: &State, what: &str) {
    let (what, with) = what.split_once(' ').unwrap_or((what, "0"));
    let number = || with.parse::<u32>().unwrap();
    match what {
        "top" => assert!(state.handle.scroll_to(&number(), RowAlign::Start)),
        "nearest" => assert!(state.handle.scroll_to(&number(), RowAlign::Nearest)),
        // Before all others.
        "add" => (0..number()).for_each(|n| state.rows.insert(0, 1_000_000 + n)),
        "remove" => state.rows.splice(0..number() as usize, []),
        "choose" => state.chosen.set(vec![number(), number() + 1]),
        "ask" => {
            let no = AlertButton::new("No").role(ButtonRole::Default);
            show_alert(AlertOptions::new("Sure?").button(no), |_| say("answered"));
        }
        "off" => state.off.set(number() == 1),
        // Until the driver says so, and not for ever.
        "busy" => {
            BUSY.store(true, Ordering::SeqCst);
            let since = Instant::now();
            while BUSY.load(Ordering::SeqCst) && since.elapsed() < Duration::from_secs(3) {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        _ => panic!("the app cannot {what}"),
    }
}

/// How high the row of `n` is, in lines, where they are not alike.
fn lines(n: u32) -> u32 {
    1 + n % 4
}

pub(super) fn table(state: &State, heights: bool) -> Table<u32, u32> {
    let off = state.off;
    let name = move |n: &u32| match heights {
        true => {
            let text: Vec<_> = (0..lines(*n)).map(|l| format!("Row {n}.{l}")).collect();
            Cell::text(text.join("\n")).lines(text.len() as u8)
        }
        false => Cell::text(format!("Row {n}")),
    };
    Table::from_store(&state.rows, |n: &u32| *n)
        .label("Rows")
        .build_rows(BuildRows::Visible)
        .column(TableColumn::new("name", "Name", name))
        .column(TableColumn::new("size", "Size", |n: &u32| {
            Cell::number(format!("{} kB", n * 7 % 1000))
        }))
        .multi_selection(state.chosen)
        .handle(&state.handle)
        .disabled(move |_| off.get())
}

/// A thousand rows, for the other cases.
pub(super) fn rows() -> Table<u32, u32> {
    table(&State::new(1000), false)
}

pub(super) fn around(table: impl Into<View>) -> View {
    Column::new()
        .padding(20.0)
        .spacing(10.0)
        .child(plain("top"))
        .child(table)
        .child(plain("last"))
        .into()
}

/// Count the frames that XAML draws from now on, for as long as the program lives.
fn count() {
    let revoker = CompositionTarget::Rendering(|_, _| {
        let rows = blank();
        let stands = DRAWN.swap(drawn(), Ordering::SeqCst) == drawn();
        FRAMES.fetch_add(1, Ordering::SeqCst);
        match is_late() {
            false => LATE_NOW.store(0, Ordering::SeqCst),
            true => {
                LATE.fetch_add(1, Ordering::SeqCst);
                // In a fast scroll each frame can be one behind and still bring
                // something new.
                if !stands {
                    LATE_NOW.store(0, Ordering::SeqCst);
                }
                let now = LATE_NOW.fetch_add(1, Ordering::SeqCst) + 1;
                LATEST.fetch_max(now, Ordering::SeqCst);
            }
        }
        if rows == 0 {
            NOW.store(0, Ordering::SeqCst);
            return;
        }
        BLANK.fetch_add(1, Ordering::SeqCst);
        MOST.fetch_max(rows, Ordering::SeqCst);
        let now = NOW.fetch_add(1, Ordering::SeqCst) + 1;
        LONGEST.fetch_max(now, Ordering::SeqCst);
    });
    std::mem::forget(revoker.unwrap());
}

fn with(ui: fn() -> View, size: (f32, f32), drive: fn(&Driver)) {
    let window = Window::new("Content", ui).size(size.0, size.1);
    let backend = WinUiBackend::new().with_tables();
    let done = run(App::new().window(window), backend, drive);
    check("the app ends well", done.is_ok(), done);
}

/// The number of `Row 12` or `Row 12.3`.
fn number(text: &str) -> Option<u32> {
    let number = text.strip_prefix("Row ")?;
    number.split(['.', '\r', '\n']).next()?.parse().ok()
}

impl Driver {
    fn table(&self) -> IUIAutomationElement {
        let find = || {
            // SAFETY: a UI Automation client.
            unsafe {
                let named = (self.automation)
                    .CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from("Rows"))
                    .ok()?;
                let all = self.root.FindAll(TreeScope_Descendants, &named).ok()?;
                (0..all.Length().ok()?)
                    .filter_map(|i| all.GetElement(i).ok())
                    .find(|element| scrolls(&self.inside(element)).is_some())
            }
        };
        assert!(wait(|| find().is_some()), "no table");
        find().unwrap()
    }

    pub(super) fn table_place(&self) -> RECT {
        // SAFETY: a plain read.
        unsafe { self.table().CurrentBoundingRectangle() }.unwrap_or_default()
    }

    fn table_middle(&self) -> POINT {
        let r = self.table_place();
        POINT {
            x: (r.left + r.right) / 2,
            y: (r.top + r.bottom) / 2,
        }
    }

    /// The texts that are drawn, from top to bottom.
    pub(super) fn texts_of_table(&self) -> Vec<Shown> {
        let table = self.table();
        let (r, scale) = (self.table_place(), self.scale());
        let points = |x: i32, from: i32| f64::from(x - from) / scale;
        let mut all: Vec<_> = (self.inside(&table).iter())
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

    /// The first column: the rows' numbers, and where each text begins.
    fn numbers(&self) -> Vec<(u32, f64)> {
        let texts = self.texts_of_table().into_iter();
        texts
            .filter_map(|t| Some((number(&t.text)?, t.top)))
            .collect()
    }

    /// Once the view stands: one place ten times.
    fn table_stands(&self) -> Vec<(u32, f64)> {
        let (mut last, mut same) = (self.numbers(), 0);
        let stands = wait(|| {
            let now = self.numbers();
            same = if now == last { same + 1 } else { 0 };
            last = now;
            same == 10
        });
        check("it stands", stands, (last.first(), last.last()));
        last
    }

    pub(super) fn table_app(&self, what: &str) {
        let at = self.mark();
        ASKED.lock().unwrap().push(what.into());
        let did = format!("did {what}");
        let done = wait(|| self.since(at).contains(&did));
        assert!(done, "the app did not {what}");
        self.settle();
    }

    /// Do `act` while the app is in the middle of something, which ends after it.
    pub(super) fn while_busy(&self, act: impl FnOnce()) {
        ASKED.lock().unwrap().push("busy".into());
        assert!(wait(|| BUSY.load(Ordering::SeqCst)), "the app is not busy");
        act();
        std::thread::sleep(Duration::from_millis(50));
        BUSY.store(false, Ordering::SeqCst);
    }

    /// Row `n` is the first one that shows.
    fn begins_with(&self, what: &str, n: u32) {
        let begins = wait(|| self.numbers().first().is_some_and(|row| row.0 == n));
        let rows = self.table_stands();
        check(what, begins && rows[0].0 == n, rows.first());
    }

    /// To the end: one turn of the wheel has no more than some notches.
    fn wheel_far(&self, at: POINT) {
        for _ in 0..8 {
            desk::wheel(at, 120);
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn percent_of_table(&self) -> f64 {
        scrolls(&self.inside(&self.table())).map_or(f64::NAN, |pattern| {
            // SAFETY: a plain read.
            unsafe { pattern.CurrentVerticalScrollPercent() }.unwrap_or(f64::NAN)
        })
    }
}

/// What has the bars.
fn scrolls(all: &[IUIAutomationElement]) -> Option<IUIAutomationScrollPattern> {
    all.iter().find_map(|element| {
        // SAFETY: a UI Automation client.
        let pattern = unsafe { element.GetCurrentPattern(UIA_ScrollPatternId) }.ok()?;
        pattern.cast().ok()
    })
}

/// One after the other, each as far under the last as the others are, to the pixels
/// that another program is told. Less may show of the first one.
fn is_even(rows: &[(u32, f64)]) -> bool {
    let whole = rows.get(1..).unwrap_or_default();
    let steps: Vec<f64> = whole.windows(2).map(|r| r[1].1 - r[0].1).collect();
    rows.len() > 3
        && rows.windows(2).all(|r| r[1].0 == r[0].0 + 1)
        && steps
            .iter()
            .all(|step| *step > 20.0 && (step - steps[0]).abs() < 2.1)
}

pub fn table_case() {
    let ui = || around(table(&State::new(1000), false));
    with(ui, (420.0, 460.0), |d| {
        let rows = d.table_stands();
        check("the rows from the first", rows[0].0 == 0, rows[0]);
        check("of one height, in order", is_even(&rows), &rows);
        let texts = d.texts_of_table();
        let heads: Vec<_> = texts[..2].iter().map(|t| &*t.text).collect();
        check("under the header", heads == ["Name", "Size"], &texts[..4]);
        let (size, width) = (&texts[3], {
            let r = d.table_place();
            f64::from(r.right - r.left) / d.scale()
        });
        check("a number", size.text == "0 kB", size);
        let clear = size.right <= width - 13.0;
        check("clear of the bar", clear, (size.right, width));
        d.look("table");

        // The user scrolls.
        let at = d.table_middle();
        desk::wheel(at, 2);
        d.until("the wheel goes down", || {
            d.numbers().first().is_some_and(|row| row.0 > 0)
        });
        let rows = d.table_stands();
        check("in order", is_even(&rows), &rows);
        // The app adds and removes what is above: they stay where they are.
        d.table_app("add 5");
        let now = d.table_stands();
        check("their rows stay", now == rows, (&rows[0], now.first()));
        d.table_app("remove 5");
        let now = d.table_stands();
        check("and again", now == rows, (&rows[0], now.first()));
        desk::wheel(at, -40);
        d.begins_with("the wheel goes to the start", 0);
        d.wheel_far(at);
        let end = wait(|| d.numbers().last().is_some_and(|row| row.0 == 999));
        let rows = d.table_stands();
        check("and to the end", end && is_even(&rows), rows.last());
        let bar = d.percent_of_table();
        check("the bar too", bar == 100.0, bar);

        // The app scrolls.
        d.table_app("top 500");
        d.begins_with("the app shows a row", 500);
        let rows = d.table_stands();
        check("in order then", is_even(&rows), &rows);
        let bar = d.percent_of_table();
        check("the bar follows", (bar - 50.0).abs() < 2.0, bar);
        let last = rows.last().unwrap().0;
        d.table_app(&format!("nearest {}", last + 3));
        let rows = d.table_stands();
        let ends = rows.iter().any(|row| row.0 == last + 3);
        check("as far as it has to", ends && rows[0].0 > 500, &rows);
        d.table_app("top 0");
        d.begins_with("and the first again", 0);
    });
}

pub fn heights() {
    let ui = || around(table(&State::new(400), true));
    with(ui, (420.0, 460.0), |d| {
        // The first lines of two rows are as far apart as the upper one is high.
        let good = |rows: &[(u32, f64)]| {
            // Less may show of the first one.
            rows[1..].windows(2).all(|r| {
                let high = f64::from(lines(r[0].0)) * 19.0;
                let step = r[1].1 - r[0].1;
                r[1].0 == r[0].0 + 1 && step >= high - 1.0 && step < high + 30.0
            })
        };
        let rows = d.table_stands();
        check("each below the last", rows.len() > 2 && good(&rows), &rows);
        d.look("table-heights");
        let at = d.table_middle();
        for way in [3, 5, -2] {
            desk::wheel(at, way);
            let rows = d.table_stands();
            check("and after the wheel", good(&rows), &rows);
        }
        d.table_app("top 200");
        d.begins_with("a row far down", 200);
        check("each there too", good(&d.table_stands()), ());
        // What comes into view above them may be higher than it was thought to be.
        let rows = d.table_stands();
        desk::wheel(at, -1);
        d.until("up again", || d.numbers().first() != rows.first());
        check("none jumps", good(&d.table_stands()), d.numbers());
        d.wheel_far(at);
        let end = wait(|| d.numbers().last().is_some_and(|row| row.0 == 399));
        let rows = d.table_stands();
        check("to the end", end && good(&rows), rows.last());
        d.look("table-heights-end");
    });
}

fn list(chosen: Signal<Option<u32>>, style: ListStyle) -> View {
    let row = |n: &u32| {
        let row = ListRow::new(format!("Row {n}")).subtitle(format!("what {n} is"));
        let row = match n % 3 {
            0 => row.icon(Icon::Folder),
            1 => row.icon(Icon::Check),
            _ => row,
        };
        row.disabled(*n == 3)
    };
    List::new(|| (0..200).collect(), |n: &u32| *n, row)
        .label("Rows")
        .build_rows(BuildRows::Visible)
        .sizing(ListSizing::Fill)
        .style(style)
        .selection(chosen)
        .into()
}

pub fn list_case() {
    let ui = || around(list(signal(Some(1)), ListStyle::Plain));
    with(ui, (360.0, 460.0), |d| {
        let rows = d.table_stands();
        check("the rows", rows[0].0 == 0 && is_even(&rows), &rows);
        let texts = d.texts_of_table();
        let two = [&texts[0], &texts[1]];
        let good = two[1].text == "what 0 is"
            && two[1].top > two[0].top
            && (two[1].left - two[0].left).abs() < 1.1;
        check("two lines, one under the other", good, two);
        let without = texts.iter().find(|t| t.text == "Row 2");
        let left = without.is_some_and(|t| t.left < two[0].left - 10.0);
        check("without an icon further left", left, without);
        d.look("table-list");
        desk::wheel(d.table_middle(), 3);
        d.until("the wheel", || {
            d.numbers().first().is_some_and(|row| row.0 > 0)
        });
        let rows = d.table_stands();
        check("in order", is_even(&rows), &rows);
    });
}

/// Do `what` and count, until the view stands again.
fn counted(d: &Driver, what: &str, act: impl FnOnce()) {
    d.table_stands();
    let all = [
        &FRAMES, &BLANK, &LONGEST, &NOW, &MOST, &LATE, &LATE_NOW, &LATEST,
    ];
    for counter in all {
        counter.store(0, Ordering::SeqCst);
    }
    let before = d.numbers();
    act();
    d.until("it goes", || d.numbers() != before);
    let after = d.table_stands();
    let [frames, blank, longest, most, late, latest] =
        [&FRAMES, &BLANK, &LONGEST, &MOST, &LATE, &LATEST]
            .map(|counter| counter.load(Ordering::SeqCst));
    println!(
        "FLING {what}: from {:?} to {:?}, {frames} frames, {blank} with a blank row, \
         {longest} one after the other, {most} rows at most; {late} behind, {latest} of them with nothing new",
        before[0].0, after[0].0
    );
    check("no blank row", blank == 0, (blank, longest));
    check("nor does it stand still", latest <= 2, latest);
}

pub fn fling() {
    let ui = || {
        count();
        around(table(&State::new(100_000), false))
    };
    with(ui, (420.0, 620.0), |d| {
        let at = d.table_middle();
        counted(d, "one notch", || desk::wheel(at, 1));
        counted(d, "fifty notches at once", || desk::wheel(at, 50));
        counted(d, "thirty times three", || {
            for _ in 0..30 {
                desk::wheel(at, 3);
                std::thread::sleep(Duration::from_millis(15));
            }
        });
        // SAFETY: input on a test machine.
        let ready = unsafe { InitializeTouchInjection(1, TOUCH_FEEDBACK_NONE) };
        check("a finger", ready.is_ok(), ready);
        for turn in 1..=3 {
            counted(d, &format!("a finger flings, {turn}"), || {
                let down = POINTER_FLAG_DOWN | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
                let stay = POINTER_FLAG_UPDATE | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
                let place = |step: i32| POINT {
                    x: at.x,
                    y: at.y + 120 - step * 60,
                };
                let _ = fingers(&[(0, place(0), down)]);
                for step in 1..=4 {
                    let _ = fingers(&[(0, place(step), stay)]);
                }
                let _ = fingers(&[(0, place(4), POINTER_FLAG_UP)]);
            });
        }
        counted(d, "the app jumps", || d.table_app("top 50000"));
        counted(d, "another program jumps", || {
            let pattern = scrolls(&d.inside(&d.table())).unwrap();
            // SAFETY: a UI Automation client.
            let done = unsafe { pattern.SetScrollPercent(UIA_ScrollPatternNoScroll, 10.0) };
            check("it may", done.is_ok(), done);
        });
    });
}

/// A table with all there is to see, and a list beside it.
fn gallery() -> View {
    let name = |n: &u32| {
        let cell = Cell::text(match n {
            6 => "a-name-that-is-much-too-long-for-its-column.tar.gz".into(),
            _ => format!("Row {n}"),
        });
        match n {
            6 => cell.truncation(Truncation::Middle),
            _ => cell.icon(if n.is_multiple_of(2) {
                Icon::Folder
            } else {
                Icon::Check
            }),
        }
    };
    let chosen = signal(vec![1, 2]);
    let sort = signal(Some(SortOrder::ascending("name")));
    let table = |separators| {
        Table::new(|| (0..60).collect(), |n: &u32| *n)
            .label("Rows")
            .build_rows(BuildRows::Visible)
            .column(TableColumn::new("name", "Name", name).sort_by(u32::cmp))
            .column(TableColumn::new("what", "What it is", |n: &u32| {
                Cell::text(format!("the kind of {n}")).secondary()
            }))
            .column(
                TableColumn::new("size", "Size", |n: &u32| {
                    Cell::number(format!("{} kB", n * 377 % 1000))
                })
                .width(TableColumnWidth::Fixed(80.0.into())),
            )
            .sort(sort)
            .separators(separators)
            .multi_selection(chosen)
            .activation(Activation::DoubleClick)
            .row_height(RowHeight::Automatic)
            .disabled(|n: &u32| *n == 4)
    };
    let side = Column::new()
        .spacing(10.0)
        .grow()
        .child(table(Separators::Automatic))
        .child(table(Separators::Alternating));
    Row::new()
        .padding(20.0)
        .spacing(16.0)
        .child(side)
        .child(
            Column::new()
                .spacing(10.0)
                .grow()
                .child(list(signal(Some(1)), ListStyle::Plain))
                .child(list(signal(Some(1)), ListStyle::Sidebar)),
        )
        .into()
}

/// An app that has table colours of its own, with WinUI's look for all else.
fn own_colors() -> Theme {
    let mut theme = Theme::fluent();
    let color = ColorValue::Rgba(aluminium_core::Rgba::rgb(0, 120, 60));
    theme.components.list_row.rest.foreground = Some(color.into());
    theme
}

pub fn looks() {
    let app = |look| {
        let window = Window::new("Content", gallery).size(840.0, 620.0);
        App::new().window(window.appearance(look))
    };
    let (light, dark) = (WindowAppearance::Light, WindowAppearance::Dark);
    let shot = |name: &'static str, app: App| {
        static NAME: Mutex<&str> = Mutex::new("");
        *NAME.lock().unwrap() = name;
        let backend = WinUiBackend::new().with_tables().keep_runtime();
        let done = run(app, backend, |d| {
            d.table();
            std::thread::sleep(Duration::from_millis(500));
            let name = *NAME.lock().unwrap();
            let _ = desk::capture_screen(&format!("table-{name}.bmp"));
        });
        check("the app ends well", done.is_ok(), done);
    };
    shot("light", app(light));
    shot("dark", app(dark));
    shot("own", app(light).theme(own_colors()));
    shot("themed", app(light).theme(Theme::macos()));
    println!("CONTRAST {:?}", desk::high_contrast(true));
    std::thread::sleep(Duration::from_millis(1500));
    shot("contrast", app(light));
    shot("contrast-own", app(light).theme(own_colors()));
    println!("CONTRAST {:?}", desk::high_contrast(false));
    let ended = Runtime::end();
    check("WinUI ends", ended.is_ok(), ended);
}

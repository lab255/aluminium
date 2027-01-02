//! `content_probe table-cells…`: the controls that an app puts in the cells of a native
//! table. `table-cells` is there with `-plain` too, the same with the controls of
//! Windows. `table-cells-touch` has a finger, `table-cells-tab` is where Tab goes, `table-cells-kept` what stays as the
//! rows scroll and go, `table-cells-slider` a slider that holds its row, and
//! `table-cells-looks` takes pictures.

use std::sync::atomic::AtomicUsize;

use aluminium_core::components::content::{
    BuildRows, Cell, RowHeight, SortOrder, Table, TableColumn, TableColumnWidth,
};
use aluminium_core::theme::Theme;
use aluminium_windows::WindowsBackend;
use windows::Win32::UI::Accessibility::{
    IUIAutomationTextPattern, TextPatternRangeEndpoint_Start, TextUnit_Character, UIA_TextPatternId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_HOME, VK_UP};
use windows::Win32::UI::Input::Pointer::*;

use super::menu_cases::{finger, is_open};
use super::press_cases::fingers;
use super::table_cases::around;
use super::table_input_cases::APART;
use super::*;

/// What the driver has the app do to its rows.
static TO_DO: AtomicUsize = AtomicUsize::new(0);

/// The rows, which the app takes away or puts in as it is told.
pub(super) fn rows(count: u32) -> Signal<Vec<u32>> {
    let rows = signal((0..count).collect::<Vec<_>>());
    interval(5, move || {
        let what = TO_DO.swap(0, Ordering::SeqCst);
        match what {
            0 => return,
            // Before all others.
            1 => rows.update(|rows| drop(rows.splice(0..0, [1000, 1001, 1002]))),
            2 => rows.update(|rows| rows.retain(|n| *n != 2)),
            _ => rows.update(|rows| rows.reverse()),
        }
        say(format!("did {what}"));
    })
    .detach();
    rows
}

/// Columns of a width each, so that a place can be told from another.
pub(super) fn column<V: Into<View>>(
    id: &'static str,
    wide: f32,
    build: impl Fn(u32) -> V + Clone + 'static,
) -> TableColumn<u32> {
    let cell = move |n: &u32| {
        let (n, build) = (*n, build.clone());
        Cell::view(move || build(n))
    };
    TableColumn::new(id, id, cell).width(TableColumnWidth::Fixed(wide.into()))
}

fn named() -> TableColumn<u32> {
    let name = TableColumn::new("name", "Name", |n: &u32| Cell::text(format!("Row {n}")));
    name.width(TableColumnWidth::Fixed(100.0.into()))
}

pub(super) fn act(n: u32) -> View {
    Button::new(format!("Do {n}"))
        .control_style(ControlStyle::Native)
        .on_click(move || say(format!("clicked {n}")))
        .test_id(format!("do {n}"))
        .into()
}

pub(super) fn note(n: u32) -> View {
    let text = signal(String::new());
    effect(move || {
        let now = text.get();
        if !now.is_empty() {
            say(format!("note {n} {now}"));
        }
    });
    TextInput::new()
        .control_style(ControlStyle::Native)
        .bind(text)
        .width(90.0)
        .on_focus(move |on| say(format!("focus {n} {on}")))
        .test_id(format!("note {n}"))
        .into()
}

pub(super) fn said_of(chosen: Signal<Vec<u32>>) {
    effect(move || {
        let now = chosen.get();
        if !now.is_empty() {
            say(format!("chosen {now:?}"));
        }
    });
}

fn table(rows: Signal<Vec<u32>>) -> Table<u32, u32> {
    let chosen = signal(Vec::new());
    said_of(chosen);
    Table::new(move || rows.get(), |n: &u32| *n)
        .label("Rows")
        .build_rows(BuildRows::Visible)
        .row_height(RowHeight::Automatic)
        .column(named())
        .column(column("act", 90.0, act))
        .column(column("note", 110.0, note))
        .multi_selection(chosen)
        .on_activate(|rows| say(format!("activated {rows:?}")))
        .context_menu(|rows| {
            let does = MenuItem::new("Do it", move || say(format!("did {rows:?}")));
            Menu::new("Rows").item(does)
        })
}

/// With a label, and with a surface that takes a click.
fn view() -> View {
    let surface = |n: u32| {
        Surface::new()
            .width(40.0)
            .height(20.0)
            .background(super::surface_cases::RED)
            .on_click(move || say(format!("surface {n}")))
            .test_id(format!("surface {n}"))
    };
    let label = |n: u32| Text::new("label").test_id(format!("label {n}"));
    let table = table(rows(100))
        .column(column("surface", 60.0, surface))
        .column(column("label", 60.0, label));
    around(table)
}

fn app(ui: fn() -> View) -> App {
    App::new().window(Window::new("Content", ui).size(560.0, 460.0))
}

fn with_winui(ui: fn() -> View, drive: fn(&Driver)) {
    let done = run(app(ui), WinUiBackend::new(), drive);
    check("the app ends well", done.is_ok(), done);
}

fn middle(r: RECT) -> POINT {
    POINT {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
    }
}

impl Driver {
    fn to_do(&self, what: usize) {
        let at = self.mark();
        TO_DO.store(what, Ordering::SeqCst);
        let did = format!("did {what}");
        let done = wait(|| self.since(at).contains(&did));
        assert!(done, "the app did not {what}");
        self.settle();
    }

    /// Where control `id` is, or what there is of it.
    fn cell_rect(&self, id: &str) -> Option<RECT> {
        let found = desk::find(&self.automation, &self.root, id).ok()?;
        // SAFETY: a plain read.
        unsafe { found.CurrentBoundingRectangle() }.ok()
    }

    /// A place on row `n` with none of its controls.
    fn beside(&self, n: u32) -> POINT {
        let name = format!("Row {n}");
        assert!(wait(|| self.text_rect(&name).is_some()), "no row {n}");
        let r = self.text_rect(&name).unwrap();
        POINT {
            x: r.left + 8,
            y: (r.top + r.bottom) / 2,
        }
    }

    /// Whether the button of row `n` is beside the row's name.
    fn is_beside(&self, n: u32) -> bool {
        let name = self.text_rect(&format!("Row {n}"));
        let button = self.cell_rect(&format!("do {n}"));
        name.zip(button).is_some_and(|(name, button)| {
            let far = (name.top + name.bottom) / 2 - (button.top + button.bottom) / 2;
            // The core has it at the top of its cell.
            button.left > name.left && f64::from(far.abs()) <= 6.0 * self.scale()
        })
    }

    /// What the app says of it, but for the focus.
    fn on_cells(&self, what: &str, act: impl Fn(), lines: &[&str]) {
        std::thread::sleep(APART);
        let at = self.mark();
        act();
        self.rows_told(what, at, lines);
    }

    /// Down and up at once, then until the rows stand.
    fn wheels(&self, over: POINT, notches: i32) {
        desk::wheel(over, notches);
        std::thread::sleep(Duration::from_millis(600));
        self.settle();
    }

    fn goes(&self, key: VIRTUAL_KEY, back: bool, to: &str) {
        match back {
            true => self.key_with(key, VK_SHIFT),
            false => self.key(key),
        }
        let come = wait(|| self.focused() == to);
        check(&format!("Tab to {to:?}"), come, self.focused());
        self.settle();
    }
}

fn presses(d: &Driver) {
    let on = |id: &str| middle(d.rect(id));
    let r = d.rect("top");
    let high = f64::from(r.bottom - r.top) / d.scale();
    let whole = (high - 32.0).abs() < 1.1;
    check("a button over the table is whole", whole, high);
    check(
        "a button beside its row",
        d.is_beside(3),
        d.cell_rect("do 3"),
    );
    d.on_cells("a button", || desk::click(on("do 3")), &["clicked 3"]);
    let twice = || {
        desk::click(on("do 3"));
        desk::click(on("do 3"));
    };
    d.on_cells("twice", twice, &["clicked 3", "clicked 3"]);
    d.on_cells("a surface", || desk::click(on("surface 2")), &["surface 2"]);
    d.on_cells("a label", || desk::click(on("label 2")), &["chosen [2]"]);
    d.on_cells("the row", || desk::click(d.beside(4)), &["chosen [4]"]);
    let dragged = |from: POINT, to: POINT| {
        desk::press(from);
        desk::move_to(to);
        desk::release();
    };
    let out = || dragged(on("do 3"), d.beside(3));
    d.on_cells("from a button to its row", out, &[]);
    let over = || dragged(d.beside(2), on("do 3"));
    d.on_cells("from a row to another's button", over, &[]);
    d.on_cells("and after it", || desk::click(d.beside(1)), &["chosen [1]"]);

    let was = d.text_rect("Row 3");
    d.wheels(on("do 2"), 2);
    let now = d.text_rect("Row 5");
    check("the wheel over a button", was != d.text_rect("Row 3"), now);
    check(
        "they go with the rows",
        d.is_beside(6) && d.is_beside(7),
        (),
    );
    d.wheels(on("note 6"), -4);
    check("and over a field", d.text_rect("Row 3") == was, ());

    let at = d.mark();
    desk::click(on("note 2"));
    d.until("a click", || d.focused() == "note 2");
    desk::type_text("ab");
    d.ends("a field hears", at, &["note 2 ab"]);
    let menu = on("do 4");
    d.on_cells(
        "a menu over a button",
        || desk::right_click(menu),
        &["chosen [4]"],
    );
    check("it came", wait(is_open), ());
    d.on_cells(
        "it does",
        || {
            d.key(VK_HOME);
            d.key(VK_RETURN);
        },
        &["did [4]"],
    );
}

pub fn cells() {
    with_winui(view, |d| {
        d.look("table-cells");
        presses(d);
    });
}

pub fn cells_plain() {
    let done = run_by(app(view), WindowsBackend::new(), |d| {
        d.look("table-cells-plain");
        presses(d);
    });
    check("the app ends well", done.is_ok(), done);
}

/// A finger on them, and one that pulls the rows from beside them.
pub fn touch() {
    with_winui(view, |d| {
        // SAFETY: input on a test machine.
        let ready = unsafe { InitializeTouchInjection(1, TOUCH_FEEDBACK_NONE) };
        check("a finger", ready.is_ok(), ready);
        let on = |id: &str| middle(d.rect(id));
        d.on_cells("a button", || finger(on("do 3")), &["clicked 3"]);
        d.on_cells("a surface", || finger(on("surface 2")), &["surface 2"]);
        d.on_cells("a label", || finger(on("label 2")), &["chosen [2]"]);
        let pulls = |from: POINT| {
            let down = POINTER_FLAG_DOWN | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
            let stay = POINTER_FLAG_UPDATE | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
            let place = |step: i32| POINT {
                x: from.x,
                y: from.y - step * 20,
            };
            let _ = fingers(&[(0, place(0), down)]);
            for step in 1..=5 {
                let _ = fingers(&[(0, place(step), stay)]);
            }
            let _ = fingers(&[(0, place(5), POINTER_FLAG_UP)]);
        };
        let was = d.text_rect("Row 7");
        d.on_cells("from beside them", || pulls(d.beside(7)), &[]);
        std::thread::sleep(Duration::from_millis(600));
        check("it scrolls", d.text_rect("Row 7") != was, ());
        check("they go with it", d.is_beside(7), ());
        let was = d.text_rect("Row 7");
        d.on_cells("from a button", || pulls(on("do 7")), &[]);
        println!("IT SCROLLS {}", d.text_rect("Row 7") != was);
    });
}

/// Tab: the rows, the controls of the row that the arrow keys are on, and out.
pub fn tab() {
    with_winui(
        || around(table(rows(100)).header(false)),
        |d| {
            // No row has the arrow keys yet: all that are in view.
            d.focus("last");
            d.key_with(VK_TAB, VK_SHIFT);
            d.settle();
            let last = d.focused();
            check(
                "back, to the last in view",
                last.starts_with("note "),
                &last,
            );
            d.focus("top");
            d.key(VK_TAB);
            d.settle();
            let rows = d.focused();
            d.goes(VK_TAB, false, "do 0");
            d.goes(VK_TAB, false, "note 0");
            d.goes(VK_TAB, false, "do 1");
            d.goes(VK_TAB, true, "note 0");
            d.goes(VK_TAB, true, "do 0");
            d.goes(VK_TAB, true, &rows);
            d.on_cells(
                "the rows have the keys",
                || {
                    d.key(VK_DOWN);
                    d.key(VK_DOWN);
                    d.key(VK_DOWN);
                },
                &["chosen [0]", "chosen [1]", "chosen [2]"],
            );
            d.goes(VK_TAB, false, "do 2");
            d.on_cells("a key in it", || d.key(VK_SPACE), &["clicked 2"]);
            d.goes(VK_TAB, false, "note 2");
            d.goes(VK_TAB, false, "last");
            d.goes(VK_TAB, true, "note 2");
            d.goes(VK_TAB, true, "do 2");
            d.goes(VK_TAB, true, &rows);
            d.goes(VK_TAB, true, "top");
            // Out of view it has none: those that are in view.
            d.wheels(d.beside(3), 6);
            let gone = d.text_rect("Row 2");
            check("its row is out of view", gone.is_none(), gone);
            d.goes(VK_TAB, false, &rows);
            d.key(VK_TAB);
            d.settle();
            let on = d.focused();
            let n = on.strip_prefix("do ").and_then(|n| n.parse().ok());
            let good = n.is_some_and(|n| n > 2 && d.is_beside(n));
            check("one that is in view", good, &on);
            d.goes(VK_TAB, false, &on.replace("do", "note"));
            d.goes(VK_TAB, false, "last");
            d.wheels(d.beside(n.unwrap_or(9) + 1), -9);
            // One that was clicked in another row.
            desk::click(middle(d.rect("note 4")));
            d.until("a click", || d.focused() == "note 4");
            d.goes(VK_TAB, false, "last");
        },
    );
}

/// Which field the app gives the focus to: its number, and one.
static TO_SHOW: AtomicUsize = AtomicUsize::new(0);

/// The height and the width of the view, and the height of a row.
const SHOWN: (f64, f64, f64) = (100.0, 170.0, 40.0);

/// Three fields in a row, the last of them wider than the view.
const FIELDS: [(&str, f32); 3] = [("near", 110.0), ("far", 110.0), ("wide", 300.0)];

/// A field in a cell that gets the focus, from the app or by Tab, is shown: up and
/// down, and sideways. Of one that is wider than the view, where one types.
pub fn shows() {
    fn view() -> View {
        let handles = [(); 12].map(|()| FocusHandle::new());
        let asked = handles.clone();
        interval(30, move || match TO_SHOW.swap(0, Ordering::SeqCst) {
            0 => {}
            what => asked[what - 1].focus(),
        })
        .detach();
        let named = TableColumn::new("name", "", |_: &u32| Cell::text(""));
        let mut table = Table::new(|| (0..4).collect(), |n: &u32| *n)
            .label("Rows")
            .header(false)
            .build_rows(BuildRows::Visible)
            .row_height(RowHeight::Fixed((SHOWN.2 as f32).into()))
            .column(named.width(TableColumnWidth::Fixed(20.0.into())));
        for (at, (name, wide)) in FIELDS.into_iter().enumerate() {
            let handles = handles.clone();
            table = table.column(column(name, wide + 20.0, move |n| {
                TextInput::new()
                    .control_style(ControlStyle::Native)
                    .width(wide)
                    .height(32.0)
                    .focus_handle(&handles[n as usize * 3 + at])
                    .test_id(format!("{name} {n}"))
            }));
        }
        let (high, wide) = (SHOWN.0 as f32, SHOWN.1 as f32);
        around(Column::new().width(wide).height(high).child(table))
    }
    with_winui(view, |d| {
        let at = |row: usize, field: usize| row * 3 + field + 1;
        let focus = |what: usize, id: &str| {
            TO_SHOW.store(what, Ordering::SeqCst);
            d.until(&format!("the app gives {id:?} the focus"), || {
                d.focused() == id
            });
            d.is_still(id);
        };
        // The first row is cut at the top then, and the third was at the bottom.
        focus(at(2, 0), "near 2");
        d.is_all_shown("at the bottom", "near 2");
        focus(at(0, 0), "near 0");
        d.is_all_shown("at the top", "near 0");
        focus(at(0, 1), "far 0");
        d.is_all_shown("at the right", "far 0");
        // What is in view of it, as UI Automation has places.
        let (left, right) = d.across("near 0");
        let cut = right - left < 100.0;
        check("another is cut at the left", cut, (left, right));
        focus(at(0, 0), "near 0");
        d.is_all_shown("at the left", "near 0");
        d.goes(VK_TAB, false, "far 0");
        d.is_still("far 0");
        d.is_all_shown("Tab, at the right", "far 0");
        d.goes(VK_TAB, true, "near 0");
        d.is_still("near 0");
        d.is_all_shown("Tab, at the left", "near 0");
        // At the far end of what is typed, which is half as wide again as the view.
        focus(at(0, 2), "wide 0");
        desk::type_text("m");
        d.is_still("wide 0");
        let caret = d.caret_across("wide 0");
        let near = caret.is_some_and(|x| (0.0..40.0).contains(&x));
        check("it fills the view from its near edge", near, caret);
        desk::type_text(&"m".repeat(29));
        d.is_still("wide 0");
        let caret = d.caret_across("wide 0");
        let seen = caret.is_some_and(|x| (0.0..=SHOWN.1).contains(&x));
        check("the caret is in view", seen, caret);
    });
}

impl Driver {
    /// From where to where `id` is in the view of the rows, from its left edge.
    fn across(&self, id: &str) -> (f64, f64) {
        let (field, view) = (self.rect(id), self.table_place());
        let points = |x: i32| f64::from(x - view.left) / self.scale();
        (points(field.left), points(field.right))
    }

    fn is_all_shown(&self, what: &str, id: &str) {
        let (field, view) = (self.rect(id), self.table_place());
        let (left, right) = self.across(id);
        let points = |y: i32| f64::from(y - view.top) / self.scale();
        let (top, bottom) = (points(field.top), points(field.bottom));
        let (high, wide, _) = SHOWN;
        let whole = (right - left, bottom - top);
        let good = left > -1.1
            && right < wide + 1.1
            && top > -1.1
            && bottom < high + 1.1
            && (whole.0 - 110.0).abs() < 1.6
            && (whole.1 - 32.0).abs() < 1.6;
        check(what, good, ((left, right), (top, bottom)));
    }

    /// Where the text of field `id` ends, which is where the caret is, in the view.
    fn caret_across(&self, id: &str) -> Option<f64> {
        // SAFETY: a UI Automation client.
        let end = unsafe {
            let text = self.element(id).GetCurrentPattern(UIA_TextPatternId).ok()?;
            let text: IUIAutomationTextPattern = text.cast().ok()?;
            let all = text.GetSelection().ok()?.GetElement(0).ok()?;
            all.MoveEndpointByUnit(TextPatternRangeEndpoint_Start, TextUnit_Character, -1)
                .ok()?;
            let places = all.GetBoundingRectangles().ok()?;
            let (mut data, mut count) = (std::ptr::null_mut(), 0);
            let automation = &self.automation;
            count += automation
                .SafeArrayToRectNativeArray(places, &mut data)
                .ok()?;
            let last = (count > 0).then(|| (*data).right);
            windows::Win32::System::Com::CoTaskMemFree(Some(data.cast()));
            last?
        };
        Some(f64::from(end - self.table_place().left) / self.scale())
    }
}

/// What is typed, and the focus, as the rows scroll, move and go.
fn keeps(d: &Driver) {
    let at = d.mark();
    desk::click(middle(d.rect("note 2")));
    d.until("a click", || d.focused() == "note 2");
    desk::type_text("ke");
    d.ends("typed", at, &["note 2 ke"]);
    let over = d.beside(3);
    let at = d.mark();
    (0..6).for_each(|_| d.wheels(over, 20));
    let far = || d.text_rect("Row 2").is_none() && d.text_rect("Row 99").is_some();
    check("far away", wait(far), d.text_rect("Row 99"));
    desk::type_text("p");
    d.ends("it still types", at, &["note 2 kep"]);
    let to_top = || (0..5).for_each(|_| d.wheels(over, -20));
    to_top();
    desk::type_text("t");
    d.ends("and back", at, &["note 2 kept"]);
    let said = d.since(at);
    let stayed = said.iter().all(|line| !line.starts_with("focus"));
    check("the focus stayed", stayed, said);
    check("in its row", d.is_beside(2), d.cell_rect("do 2"));

    d.to_do(1);
    to_top();
    check("with others before it", d.is_beside(2), d.cell_rect("do 2"));
    check("and those too", d.is_beside(1001), d.cell_rect("do 1001"));
    check("the focus is there", d.focused() == "note 2", d.focused());
    d.to_do(3);
    to_top();
    check("turned round", d.is_beside(99) && d.is_beside(98), ());
    d.to_do(3);
    to_top();
    check("and again", d.is_beside(1001) && d.is_beside(2), ());
    check("it has it still", d.focused() == "note 2", d.focused());

    d.to_do(2);
    check("its row goes", wait(|| d.cell_rect("note 2").is_none()), ());
    let at = d.mark();
    d.key(VK_DOWN);
    d.settle();
    let said = d.since(at);
    let good = said.len() == 1 && said[0].starts_with("chosen [");
    check("the table has the keys", good, (said, d.focused()));
}

pub fn kept() {
    with_winui(|| around(table(rows(100))), keeps);
}

pub fn kept_plain() {
    let app = app(|| around(table(rows(100))));
    let done = run_by(app, WindowsBackend::new(), keeps);
    check("the app ends well", done.is_ok(), done);
}

/// The rows whose sliders went, which only the app can say: assistive technology has
/// none that is out of view.
static GONE: Mutex<Vec<u32>> = Mutex::new(Vec::new());

fn has_gone(row: u32) -> bool {
    GONE.lock().unwrap().contains(&row)
}

/// Sliders and lists to pick from.
fn levels() -> View {
    let level = |n: u32| {
        let at = signal(0.0);
        on_cleanup(move || GONE.lock().unwrap().push(n));
        Slider::new(0.0, 100.0)
            .control_style(ControlStyle::Native)
            .value(move || at.get())
            .on_change(move |to| {
                at.set(to);
                say(format!("level {n}"));
            })
            .width(140.0)
            .test_id(format!("level {n}"))
    };
    let pick = |n: u32| {
        let at = signal(0);
        Select::new(["A", "B", "C"].map(String::from).to_vec())
            .control_style(ControlStyle::Native)
            .selected(move || at.get())
            .on_select(move |to| {
                at.set(to);
                say(format!("pick {n} {to}"));
            })
            .width(90.0)
            .test_id(format!("pick {n}"))
    };
    let rows = rows(200);
    let table = Table::new(move || rows.get(), |n: &u32| *n)
        .label("Rows")
        .build_rows(BuildRows::Visible)
        .column(named())
        .column(column("level", 160.0, level))
        .column(column("pick", 110.0, pick));
    around(table)
}

pub fn slider() {
    with_winui(levels, |d| {
        let r = d.rect("level 1");
        let from = POINT {
            x: r.left + (10.0 * d.scale()) as i32,
            y: (r.top + r.bottom) / 2,
        };
        let at = d.mark();
        desk::press(from);
        desk::move_to(POINT {
            x: from.x + 30,
            ..from
        });
        d.until("it is pulled", || d.since(at).contains(&"level 1".into()));
        for _ in 0..6 {
            d.wheels(d.beside_any(), 20);
        }
        check("far away", d.text_rect("Row 1").is_none(), ());
        check("another row is gone", wait(|| has_gone(3)), ());
        check("its own is held", !has_gone(1), ());
        let at = d.mark();
        desk::move_to(POINT {
            x: from.x + 60,
            ..from
        });
        d.until("it is still pulled", || {
            d.since(at).contains(&"level 1".into())
        });
        desk::release();
        for notches in [-1, 1] {
            d.wheels(d.beside_any(), notches);
        }
        // It would hold its row by the focus too.
        d.focus("top");
        check("let go", wait(|| has_gone(1)), ());
        for _ in 0..6 {
            d.wheels(d.beside_any(), -20);
        }
        // The list of one opens at its place, and it hears.
        let at = d.mark();
        d.click("pick 2");
        std::thread::sleep(Duration::from_millis(600));
        let _ = desk::capture_screen("table-cells-pick.bmp");
        d.key(VK_DOWN);
        d.key(VK_RETURN);
        d.ends("one is picked", at, &["pick 2 1"]);

        // The row goes in the middle of it.
        let r = d.rect("level 2");
        let from = POINT {
            x: r.left + (10.0 * d.scale()) as i32,
            y: (r.top + r.bottom) / 2,
        };
        desk::press(from);
        desk::move_to(POINT {
            x: from.x + 30,
            ..from
        });
        d.to_do(2);
        check(
            "the row goes",
            wait(|| d.cell_rect("level 2").is_none()),
            (),
        );
        desk::release();
        d.settle();
        let at = d.mark();
        let r = d.rect("level 3");
        desk::click(middle(r));
        d.ends("and the next one works", at, &["level 3"]);
    });
}

impl Driver {
    /// A place on the names of the rows, whichever they are.
    fn beside_any(&self) -> POINT {
        let (top, last) = (self.rect("top"), self.rect("last"));
        POINT {
            x: top.left + 30,
            y: (top.bottom + last.top) / 2,
        }
    }
}

fn gallery() -> View {
    let (on, chosen) = (signal(true), signal(vec![1]));
    let style = signal(Some(SortOrder::ascending("name")));
    let kind = move |n: u32| -> View {
        match n % 6 {
            0 => Button::new("Open").into(),
            1 => TextInput::new().placeholder("A note").width(120.0).into(),
            2 => Switch::new().bind(on).into(),
            3 => Slider::new(0.0, 10.0).width(120.0).into(),
            4 => Checkbox::new("Ready").bind(on).into(),
            _ => Text::new("only words").into(),
        }
    };
    let table = |header| {
        Table::new(|| (0..40).collect(), |n: &u32| *n)
            .label("Rows")
            .build_rows(BuildRows::Visible)
            .row_height(RowHeight::Automatic)
            .header(header)
            .column(named())
            .column(column("what", 180.0, kind))
            .sort(style)
            .multi_selection(chosen)
    };
    Row::new()
        .padding(20.0)
        .spacing(16.0)
        .child(Column::new().grow().child(plain("top")).child(table(true)))
        .child(Column::new().grow().child(table(false)))
        .into()
}

pub fn looks() {
    let (light, dark) = (WindowAppearance::Light, WindowAppearance::Dark);
    for (name, theme, look) in [
        ("light", Theme::fluent(), light),
        ("dark", Theme::fluent(), dark),
        ("themed", Theme::macos(), light),
        ("contrast", Theme::fluent(), light),
    ] {
        if name == "contrast" {
            println!("CONTRAST {:?}", desk::high_contrast(true));
            std::thread::sleep(Duration::from_millis(1500));
        }
        static NAME: Mutex<&str> = Mutex::new("");
        *NAME.lock().unwrap() = name;
        let window = Window::new("Content", gallery).size(760.0, 480.0);
        let app = App::new().window(window.appearance(look)).theme(theme);
        let backend = WinUiBackend::new().keep_runtime();
        let done = run(app, backend, |d| {
            d.focus("top");
            // The header, the rows, and what is in the chosen one.
            for _ in 0..3 {
                d.key(VK_TAB);
                d.settle();
            }
            std::thread::sleep(Duration::from_millis(500));
            let name = *NAME.lock().unwrap();
            let _ = desk::capture_screen(&format!("table-cells-{name}.bmp"));
            // The ring of a row, over what is in it.
            desk::click(d.beside(2));
            d.key(VK_DOWN);
            d.key(VK_UP);
            d.settle();
            std::thread::sleep(Duration::from_millis(300));
            let _ = desk::capture_screen(&format!("table-cells-{name}-row.bmp"));
            desk::wheel(d.beside(4), 1);
            std::thread::sleep(Duration::from_millis(700));
            let _ = desk::capture_screen(&format!("table-cells-{name}-scrolled.bmp"));
        });
        check("the app ends well", done.is_ok(), done);
    }
    println!("CONTRAST {:?}", desk::high_contrast(false));
    let ended = Runtime::end();
    check("WinUI ends", ended.is_ok(), ended);
}

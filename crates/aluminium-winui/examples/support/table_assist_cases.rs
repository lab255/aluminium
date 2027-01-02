//! `content_probe table-assist…`: what another program reads of a native table, and does
//! with it, as a screen reader would. `table-assist` has the rows, `table-assist-list`
//! those of a list (with `-plain` too, the same with the controls of Windows, whose
//! answers count), `table-assist-cells` the header, the controls in cells and what is
//! told of changes, `table-assist-press` has the press of a row, which opens it (with
//! `-plain` too), and `table-assist-far` asks from a process of its own for rows that
//! are far away.

use aluminium_core::components::content::{
    Activation, BuildRows, Cell, ListStyle, SortOrder, Table, TableColumn, TableColumnWidth,
};
use aluminium_windows::WindowsBackend;
use windows::core::BSTR;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;

use super::state_cases::{heard, listener, once};
use super::table_cases::{around, list, table, State};
use super::table_cell_cases::{act, column, note, said_of};
use super::table_header_cases::{ask_when_told, ASK};
use super::*;

type Element = IUIAutomationElement;

const MANY: u32 = 100_000;

fn with_winui(app: App, drive: fn(&Driver)) {
    let done = run(app, WinUiBackend::new(), drive);
    check("the app ends well", done.is_ok(), done);
}

fn with_windows(app: App, drive: fn(&Driver)) {
    let done = run_by(app, WindowsBackend::new(), drive);
    check("the app ends well", done.is_ok(), done);
}

fn app(ui: fn() -> View) -> App {
    App::new().window(Window::new("Content", ui).size(420.0, 460.0))
}

fn rows() -> View {
    let state = State::new(MANY);
    let chosen = state.chosen;
    effect(move || {
        let now = chosen.get();
        if !now.is_empty() {
            say(format!("chosen {now:?}"));
        }
    });
    let table = table(&state, false)
        .activation(Activation::DoubleClick)
        .on_activate(|rows| say(format!("activated {rows:?}")));
    around(table)
}

// SAFETY of the calls below: plain calls of a UI Automation client.

fn name(of: &Element) -> String {
    unsafe { of.CurrentName() }.unwrap_or_default().to_string()
}

fn kind(of: &Element) -> i32 {
    unsafe { of.CurrentControlType() }.unwrap_or_default().0
}

fn has<T: Interface>(of: &Element, pattern: UIA_PATTERN_ID) -> Option<T> {
    unsafe { of.GetCurrentPattern(pattern) }.ok()?.cast().ok()
}

fn number(of: &Element, property: UIA_PROPERTY_ID) -> i32 {
    let value = unsafe { of.GetCurrentPropertyValue(property) };
    value
        .ok()
        .and_then(|v| i32::try_from(&v).ok())
        .unwrap_or(-1)
}

fn place(of: &Element) -> RECT {
    unsafe { of.CurrentBoundingRectangle() }.unwrap_or_default()
}

fn is_off(of: &Element) -> bool {
    unsafe { of.CurrentIsOffscreen() }.is_ok_and(|off| off.as_bool())
}

fn is_selected(of: &Element) -> bool {
    let pattern = has::<IUIAutomationSelectionItemPattern>(of, UIA_SelectionItemPatternId);
    pattern.is_some_and(|p| unsafe { p.CurrentIsSelected() }.is_ok_and(|is| is.as_bool()))
}

fn names_in(all: windows::core::Result<IUIAutomationElementArray>) -> Vec<String> {
    let count = |all: &IUIAutomationElementArray| unsafe { all.Length() }.unwrap_or(0);
    let names = |all: IUIAutomationElementArray| {
        (0..count(&all))
            .filter_map(|n| unsafe { all.GetElement(n) }.ok())
            .map(|one| name(&one))
            .collect()
    };
    all.map(names).unwrap_or_default()
}

/// What is the matter with it, by its number.
fn refusal<T>(done: &windows::core::Result<T>) -> u32 {
    done.as_ref().err().map_or(0, |why| why.code().0 as u32)
}

impl Driver {
    pub(super) fn rows_grid(&self) -> Element {
        let find = || unsafe {
            let kind = |id: UIA_CONTROLTYPE_ID| {
                let value = VARIANT::from(id.0);
                (self.automation).CreatePropertyCondition(UIA_ControlTypePropertyId, &value)
            };
            let (grid, list) = (kind(UIA_DataGridControlTypeId), kind(UIA_ListControlTypeId));
            let either = self.automation.CreateOrCondition(&grid.ok()?, &list.ok()?);
            self.root
                .FindFirst(TreeScope_Descendants, &either.ok()?)
                .ok()
        };
        if !wait(|| find().is_some()) {
            self.print();
            panic!("no table");
        }
        find().unwrap()
    }

    /// What is in `of`, as a screen reader goes through it.
    pub(super) fn parts(&self, of: &Element) -> Vec<Element> {
        unsafe {
            let walker = self.automation.ControlViewWalker().unwrap();
            let mut next = walker.GetFirstChildElement(of);
            let mut all = Vec::new();
            while let Ok(element) = next {
                next = walker.GetNextSiblingElement(&element);
                all.push(element);
            }
            all
        }
    }

    fn parent(&self, of: &Element) -> Option<Element> {
        unsafe {
            self.automation
                .ControlViewWalker()
                .ok()?
                .GetParentElement(of)
        }
        .ok()
    }

    /// Its rows in view.
    pub(super) fn lines(&self) -> Vec<Element> {
        let rows = [UIA_DataItemControlTypeId.0, UIA_ListItemControlTypeId.0];
        let mut all = self.parts(&self.rows_grid());
        all.retain(|part| rows.contains(&kind(part)));
        all
    }

    fn line(&self, name_of: &str) -> Option<Element> {
        self.lines().into_iter().find(|line| name(line) == name_of)
    }

    fn is_same(&self, one: &Element, other: &Element) -> bool {
        unsafe { self.automation.CompareElements(one, other) }.is_ok_and(|same| same.as_bool())
    }

    fn with_keyboard(&self) -> String {
        unsafe { self.automation.GetFocusedElement() }.map_or_else(|e| e.message(), |e| name(&e))
    }

    fn at_point(&self, at: POINT) -> (i32, String) {
        let found = unsafe { self.automation.ElementFromPoint(at) };
        found.map_or((0, String::new()), |found| (kind(&found), name(&found)))
    }
}

fn middle(r: RECT) -> POINT {
    POINT {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
    }
}

fn reads(d: &Driver) {
    d.until("the rows come", || d.line("Row 0").is_some());
    d.look("table-assist");
    let grid = d.rows_grid();
    check(
        "a grid",
        kind(&grid) == UIA_DataGridControlTypeId.0,
        kind(&grid),
    );
    check("called so", name(&grid) == "Rows", name(&grid));
    let lines = d.lines();
    let names: Vec<_> = lines.iter().map(name).collect();
    let good = names
        .iter()
        .enumerate()
        .all(|(n, name)| *name == format!("Row {n}"));
    check("its rows in view", good && names.len() > 5, &names);
    let first = &lines[1];
    let set = (
        number(first, UIA_PositionInSetPropertyId),
        number(first, UIA_SizeOfSetPropertyId),
    );
    check("the second of all", set == (2, MANY as i32), set);
    let cells = d.parts(first);
    let said: Vec<_> = cells.iter().map(|cell| (kind(cell), name(cell))).collect();
    let text = UIA_TextControlTypeId.0;
    check(
        "its cells",
        said == [(text, "Row 1".into()), (text, "7 kB".into())],
        said,
    );
    let up = d.parent(&cells[1]).map(|row| d.is_same(&row, first));
    check("and back to it", up == Some(true), up);
    let up = d.parent(first).map(|up| d.is_same(&up, &grid));
    check("and to the table", up == Some(true), up);

    // Where they are.
    let (all, row, cell) = (place(&grid), place(first), place(&cells[1]));
    let high = f64::from(row.bottom - row.top) / d.scale();
    let inside = |r: RECT, of: RECT| {
        r.left >= of.left - 1
            && r.right <= of.right + 1
            && r.top >= of.top - 1
            && r.bottom <= of.bottom + 1
    };
    let good = inside(row, all) && inside(cell, row) && cell.left > row.left;
    check(
        "a row's place",
        good && (20.0..60.0).contains(&high),
        (all, row, cell),
    );
    let steps = lines[1..4]
        .windows(2)
        .all(|r| (place(&r[0]).bottom - place(&r[1]).top).abs() < 4);
    check(
        "each below the last",
        steps,
        lines[1..4].iter().map(place).collect::<Vec<_>>(),
    );
    let found = d.at_point(middle(row));
    check("found at its place", found.1 == "Row 1", found);

    // The titles, for a cell and as a part of the table.
    let of: IUIAutomationTableItemPattern = has(&cells[1], UIA_TableItemPatternId).unwrap();
    let own = names_in(unsafe { of.GetCurrentColumnHeaderItems() });
    check("a cell's title", own == ["Size"], own);
    let header = d.parts(&grid).swap_remove(0);
    let titles: Vec<_> = d.parts(&header).iter().map(name).collect();
    let good = kind(&header) == UIA_HeaderControlTypeId.0 && titles == ["Name", "Size"];
    check("the header", good, titles);

    // Any of them, by its number.
    let items: IUIAutomationGridPattern = has(&grid, UIA_GridPatternId).unwrap();
    let count = unsafe {
        (
            items.CurrentRowCount().unwrap(),
            items.CurrentColumnCount().unwrap(),
        )
    };
    check("how many", count == (MANY as i32, 2), count);
    let since = Instant::now();
    let far = unsafe { items.GetItem(50_000, 1) };
    let far = match far {
        Ok(far) => far,
        Err(why) => return check("one far away", false, why),
    };
    let took = since.elapsed();
    check(
        "one far away",
        name(&far) == "0 kB" && is_off(&far),
        (name(&far), is_off(&far), took),
    );
    let is: Option<IUIAutomationGridItemPattern> = has(&far, UIA_GridItemPatternId);
    let is = is.map(|is| unsafe { (is.CurrentRow().unwrap(), is.CurrentColumn().unwrap()) });
    check("which it is", is == Some((50_000, 1)), is);
    let row = d.parent(&far).map(|row| name(&row));
    check("its row", row.as_deref() == Some("Row 50000"), row);
    let none = unsafe { items.GetItem(MANY as i32, 0) };
    check("none after the last", none.is_err(), refusal(&none));

    // And by its name.
    let holds: IUIAutomationItemContainerPattern = has(&grid, UIA_ItemContainerPatternId).unwrap();
    let find = |after: Option<&Element>, property, value: &str| unsafe {
        holds.FindItemByProperty(after, property, &VARIANT::from(BSTR::from(value)))
    };
    let since = Instant::now();
    let found = find(None, UIA_NamePropertyId, "Row 70000");
    let took = since.elapsed();
    let seen = found.as_ref().map(name);
    check("by name", seen.as_deref() == Ok("Row 70000"), (&seen, took));
    if let Ok(found) = found {
        let place_in = number(&found, UIA_PositionInSetPropertyId);
        check("its number", place_in == 70_001, place_in);
        let here: Option<IUIAutomationVirtualizedItemPattern> =
            has(&found, UIA_VirtualizedItemPatternId);
        let done = here.map(|here| unsafe { here.Realize() });
        check("it is brought", matches!(done, Some(Ok(()))), done);
        d.until("into view", || {
            d.line("Row 70000").is_some() && !is_off(&found)
        });
        let same = d
            .line("Row 70000")
            .is_some_and(|line| d.is_same(&line, &found));
        check("the same one", same, ());
        let next =
            unsafe { holds.FindItemByProperty(&found, UIA_PROPERTY_ID(0), &VARIANT::default()) };
        let next = next.as_ref().map(name);
        check("the one after it", next.as_deref() == Ok("Row 70001"), next);
    }
    let none = find(None, UIA_NamePropertyId, "Nobody");
    check("none of that name", none.is_err(), refusal(&none));
    let other = find(None, UIA_ClassNamePropertyId, "Row 1");
    check("not by something else", other.is_err(), refusal(&other));

    // Scrolled by it.
    let bars: IUIAutomationScrollPattern = has(&grid, UIA_ScrollPatternId).unwrap();
    let at = || unsafe { bars.CurrentVerticalScrollPercent() }.unwrap_or(-9.0);
    let done = unsafe { bars.SetScrollPercent(-1.0, 50.0) };
    d.until("half way", || {
        (at() - 50.0).abs() < 0.1 && d.line("Row 50000").is_some()
    });
    check(
        "by percent",
        done.is_ok(),
        (at(), d.lines().first().map(name)),
    );
    let before = d.lines().first().map(name);
    let done = unsafe { bars.Scroll(ScrollAmount_NoAmount, ScrollAmount_LargeIncrement) };
    d.until("a page on", || d.lines().first().map(name) > before);
    check("by a page", done.is_ok(), d.lines().first().map(name));
    let _ = unsafe { bars.SetScrollPercent(-1.0, 0.0) };
    d.until("to the start", || d.line("Row 0").is_some());

    // Selected by it.
    let selects = |line: &Element, how: u8| unsafe {
        let item: IUIAutomationSelectionItemPattern =
            has(line, UIA_SelectionItemPatternId).unwrap();
        match how {
            0 => item.Select(),
            1 => item.AddToSelection(),
            _ => item.RemoveFromSelection(),
        }
    };
    let (two, four) = (d.line("Row 2").unwrap(), d.line("Row 4").unwrap());
    let at = d.mark();
    let done = selects(&two, 0);
    check("select", done.is_ok() && is_selected(&two), done);
    d.told("the app hears", at, &["chosen [2]"]);
    let at = d.mark();
    let done = selects(&four, 1);
    check(
        "and another",
        done.is_ok() && is_selected(&four) && is_selected(&two),
        done,
    );
    d.told("of both", at, &["chosen [2, 4]"]);
    let all: IUIAutomationSelectionPattern = has(&grid, UIA_SelectionPatternId).unwrap();
    let list = unsafe { all.GetCurrentSelection() }.map(|all| unsafe {
        let count = all.Length().unwrap();
        (0..count)
            .map(|n| name(&all.GetElement(n).unwrap()))
            .collect::<Vec<_>>()
    });
    check(
        "which are",
        list.as_ref().is_ok_and(|l| l == &["Row 2", "Row 4"]),
        list,
    );
    let at = d.mark();
    let done = selects(&two, 2);
    check("one no more", done.is_ok() && !is_selected(&two), done);
    d.told("the app too", at, &["chosen [4]"]);

    // The keyboard.
    let six = d.line("Row 6").unwrap();
    let done = unsafe { six.SetFocus() };
    check("the focus", done.is_ok(), done);
    d.until("is on the row", || d.with_keyboard() == "Row 6");
    d.key(VIRTUAL_KEY(0x28));
    d.until("and goes on", || d.with_keyboard() == "Row 7");

    // It goes with its row.
    d.table_app("add 3");
    let now = number(&six, UIA_PositionInSetPropertyId);
    check(
        "a row that moved",
        name(&six) == "Row 6" && now == 10,
        (name(&six), now),
    );
    let gone = d.line("Row 1000002").or_else(|| {
        let _ = unsafe { bars.SetScrollPercent(-1.0, 0.0) };
        d.until("up", || d.line("Row 1000002").is_some());
        d.line("Row 1000002")
    });
    let gone = gone.unwrap();
    d.table_app("remove 3");
    let why = unsafe { gone.CurrentName() };
    check(
        "one that is gone",
        refusal(&why) == 0x8004_0201,
        (refusal(&why), &why),
    );

    // Behind a dialog, and disabled.
    d.table_app("ask");
    d.until("it asks", || window("Sure?").is_some());
    let done = selects(&two, 0);
    check(
        "not behind a dialog",
        refusal(&done) == 0x8004_0200,
        refusal(&done),
    );
    d.answer_in("Sure?", "No");
    d.table_app("off 1");
    let done = selects(&two, 0);
    check(
        "nor disabled",
        refusal(&done) == 0x8004_0200,
        refusal(&done),
    );
    check("still to read", name(&two) == "Row 2", name(&two));
    d.table_app("off 0");
}

pub fn assist() {
    with_winui(app(rows), reads);
}

/// A program gets all the titles at once, too.
fn reads_plain(d: &Driver) {
    reads(d);
    let of: IUIAutomationTablePattern = has(&d.rows_grid(), UIA_TablePatternId).unwrap();
    let all = names_in(unsafe { of.GetCurrentColumnHeaders() });
    check("all titles", all == ["Name", "Size"], all);
}

pub fn assist_plain() {
    with_windows(app(rows), reads_plain);
}

fn one_list() -> View {
    around(list(signal(None), ListStyle::Plain))
}

fn reads_list(d: &Driver) {
    d.until("the rows come", || !d.lines().is_empty());
    d.print();
    let all = d.rows_grid();
    check("a list", kind(&all) == UIA_ListControlTypeId.0, kind(&all));
    let lines = d.lines();
    let good = lines
        .iter()
        .all(|line| kind(line) == UIA_ListItemControlTypeId.0);
    check(
        "of its rows",
        good,
        lines.iter().map(name).collect::<Vec<_>>(),
    );
    check("with no cells", d.parts(&lines[0]).is_empty(), ());
    let press = press_of(&lines[0]).is_none();
    check("and no press, as the app opens none", press, ());
    check(
        "and no grid",
        has::<IUIAutomationGridPattern>(&all, UIA_GridPatternId).is_none(),
        (),
    );
}

pub fn assist_list() {
    with_winui(app(one_list), reads_list);
}

pub fn assist_list_plain() {
    with_windows(app(one_list), reads_list);
}

/// Columns that are wider than the view, with a button and a field in each row.
fn with_controls() -> View {
    let (sort, chosen) = (signal(None::<SortOrder>), signal(Vec::new()));
    effect(move || {
        if let Some(order) = sort.get() {
            say(format!("by {} {:?}", order.column, order.direction));
        }
    });
    said_of(chosen);
    let name = TableColumn::new("name", "Name", |n: &u32| Cell::text(format!("Row {n}")));
    let name = name.width(TableColumnWidth::Fixed(160.0.into()));
    let table = Table::new(|| (0..100).collect(), |n: &u32| *n)
        .label("Rows")
        .build_rows(BuildRows::Visible)
        .column(name.sort_by(u32::cmp))
        .column(column("act", 140.0, act))
        .column(column("note", 300.0, note))
        .row_test_id(|n: &u32| format!("row {n}"))
        .sort(sort)
        .multi_selection(chosen)
        .on_activate(|rows| say(format!("activated {rows:?}")));
    ask_when_told(|| {
        let no = AlertButton::new("No").role(ButtonRole::Default);
        show_alert(AlertOptions::new("Sure?").button(no), |_| say("answered"));
    });
    around(table)
}

/// Up from `of` to the table, by what each is called.
fn way_up(d: &Driver, of: &Element) -> Vec<(i32, String)> {
    let mut way = Vec::new();
    let mut at = d.parent(of);
    while let Some(up) = at.filter(|_| way.len() < 5) {
        way.push((kind(&up), name(&up)));
        if kind(&up) == UIA_DataGridControlTypeId.0 {
            break;
        }
        at = d.parent(&up);
    }
    way
}

fn reads_cells(d: &Driver) {
    d.until("the rows come", || d.line("Row 1").is_some());
    d.look("table-assist-cells");
    let grid = d.rows_grid();

    // The header.
    let header = d.parts(&grid).swap_remove(0);
    let header_is = kind(&header) == UIA_HeaderControlTypeId.0;
    check("the header is first", header_is, kind(&header));
    let titles = d.parts(&header);
    let names: Vec<_> = titles.iter().map(name).collect();
    let all = titles
        .iter()
        .all(|title| kind(title) == UIA_HeaderItemControlTypeId.0);
    check("its titles", all && names == ["Name", "act", "note"], names);
    let (all, title) = (place(&grid), place(&titles[0]));
    let first = place(&d.line("Row 0").unwrap());
    let good = title.top >= all.top && (title.bottom - first.top).abs() < 4;
    check("over the rows", good, (all, title, first));
    let cut = place(&titles[2]);
    check(
        "one is cut",
        cut.left < all.right && cut.right <= all.right + 1,
        cut,
    );
    let found = d.at_point(middle(title));
    let good = found == (UIA_HeaderItemControlTypeId.0, "Name".into());
    check("a title at its place", good, found);
    let sorts = |title: &Element| has::<IUIAutomationInvokePattern>(title, UIA_InvokePatternId);
    check("one cannot sort", sorts(&titles[1]).is_none(), ());
    let at = d.mark();
    let done = sorts(&titles[0]).map(|title| unsafe { title.Invoke() });
    check("one can", matches!(done, Some(Ok(()))), done);
    d.ends("and does", at, &["by name Ascending"]);
    let done = unsafe { titles[0].SetFocus() };
    check("the focus on it", done.is_ok(), done);
    d.until("it has the keyboard", || d.with_keyboard() == "Name");
    // The controls.
    let row = d.line("Row 1").unwrap();
    let cells = d.parts(&row);
    let of: IUIAutomationTableItemPattern = has(&cells[1], UIA_TableItemPatternId).unwrap();
    let title = unsafe {
        of.GetCurrentColumnHeaderItems()
            .and_then(|all| all.GetElement(0))
    };
    let title = title.as_ref().map(name);
    check(
        "a cell knows its title",
        title.as_deref() == Ok("act"),
        title,
    );
    check("one of text has none", d.parts(&cells[0]).is_empty(), ());
    let inside = d.parts(&cells[1]);
    let said: Vec<_> = inside.iter().map(|one| (kind(one), name(one))).collect();
    let button = UIA_ButtonControlTypeId.0;
    check("one has a button", said == [(button, "Do 1".into())], said);
    let Some(act) = inside.first() else {
        return;
    };
    let (cell, line) = (UIA_TextControlTypeId.0, UIA_DataItemControlTypeId.0);
    let way = way_up(d, act);
    let good = way.len() == 3 && way[0].0 == cell && way[1] == (line, "Row 1".into());
    check("and it is in it", good && way[2].1 == "Rows", way);
    let found = d.at_point(middle(place(act)));
    check("at its place", found == (button, "Do 1".into()), found);
    let at = d.mark();
    let press: IUIAutomationInvokePattern = has(act, UIA_InvokePatternId).unwrap();
    let done = unsafe { press.Invoke() };
    check("press it", done.is_ok(), done);
    d.ends("the app hears", at, &["clicked 1"]);
    ASK.store(true, Ordering::SeqCst);
    d.until("it asks", || window("Sure?").is_some());
    let done = unsafe { press.Invoke() };
    let refused = refusal(&done) == 0x8004_0200;
    check("not behind a dialog", refused, refusal(&done));
    d.answer_in("Sure?", "No");
    let inside = d.parts(&cells[2]);
    let Some(note) = inside.first() else {
        return check("the field", false, ());
    };
    let done = unsafe { note.SetFocus() };
    d.until("the field has the keyboard", || d.focused() == "note 1");
    let way = unsafe { d.automation.GetFocusedElement() }.map(|on| way_up(d, &on));
    let good = way
        .as_ref()
        .is_ok_and(|way| way.len() == 3 && way[1].1 == "Row 1");
    check("and is in its row", good, (done, way));

    // Sideways.
    let bars: IUIAutomationScrollPattern = has(&grid, UIA_ScrollPatternId).unwrap();
    let done = unsafe { bars.SetScrollPercent(100.0, -1.0) };
    d.until("to its other end", || {
        is_off(&cells[0]) && is_off(&titles[0])
    });
    let (all, last) = (place(&grid), place(&cells[2]));
    let good = last.right <= all.right + 1 && f64::from(all.right - last.right) < 20.0 * d.scale();
    check("its last cell", done.is_ok() && good, (all, last));

    // What another process is told.
    let _ = unsafe { bars.SetScrollPercent(0.0, 0.0) };
    d.until("back", || !is_off(&cells[0]));
    d.focus("top");
    d.settle();
    let mut client = listener(d.hwnd);
    let pick = |line: &str| -> IUIAutomationSelectionItemPattern {
        has(&d.line(line).unwrap(), UIA_SelectionItemPatternId).unwrap()
    };
    let at = d.mark();
    let done = unsafe { pick("Row 2").Select() };
    check("choose one", done.is_ok(), done);
    d.ends("the app hears that", at, &["chosen [2]"]);
    let one = format!("Row 2 event {}", UIA_SelectionItem_ElementSelectedEventId.0);
    once("another process too", &one);
    let keyboard = wait(|| heard("focus row 2 in the window") > 0);
    check("and of the keyboard", keyboard, ());
    d.key(VIRTUAL_KEY(0x28));
    let one = format!("Row 3 event {}", UIA_SelectionItem_ElementSelectedEventId.0);
    once("the next one by key", &one);
    let keyboard = wait(|| heard("focus row 3 in the window") > 0);
    check("with the keyboard", keyboard, ());
    let field = d
        .parts(&d.parts(&d.line("Row 1").unwrap())[2])
        .swap_remove(0);
    let done = unsafe { field.SetFocus() };
    let told = wait(|| heard("focus note 1 in row 1 in the window") > 0);
    check("a field in a cell", done.is_ok() && told, done);
    let many = format!("Rows event {}", UIA_Selection_InvalidatedEventId.0);
    let was = heard(&many);
    let done = unsafe { pick("Row 5").AddToSelection() };
    let told = wait(|| heard(&many) > was);
    check("two are chosen", done.is_ok() && told, done);
    let rows = format!(
        "Rows structure {}",
        StructureChangeType_ChildrenInvalidated.0
    );
    let was = heard(&rows);
    let done = unsafe { bars.SetScrollPercent(-1.0, 50.0) };
    let told = wait(|| heard(&rows) > was);
    check("other rows show", done.is_ok() && told, done);
    drop(client.stdin.take());
    let _ = client.wait();
}

pub fn assist_cells() {
    with_winui(app(with_controls), reads_cells);
}

/// `content_probe far <window>`: the other process of `table-assist-far`. It says how
/// long it takes to get rows that nobody sees, as a screen reader would ask for them.
pub fn far_away() {
    let hwnd = std::env::args().nth(2).and_then(|at| at.parse().ok());
    let hwnd = HWND(hwnd.unwrap_or(0_isize) as *mut c_void);
    let automation = desk::automation().unwrap();
    let say = |what: &str, saw: String, since: Instant| {
        println!("FAR {what}|{saw}|{}", since.elapsed().as_micros());
    };
    unsafe {
        let root = automation.ElementFromHandle(hwnd).unwrap();
        let kind = VARIANT::from(UIA_DataGridControlTypeId.0);
        let kind = automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &kind);
        let since = Instant::now();
        let grid = root.FindFirst(TreeScope_Descendants, &kind.unwrap());
        let grid = grid.unwrap();
        say("table", name(&grid), since);
        let items: IUIAutomationGridPattern = has(&grid, UIA_GridPatternId).unwrap();
        for (n, row) in [50_000, 99_999, 12_345, 50_001].into_iter().enumerate() {
            let since = Instant::now();
            let item = items.GetItem(row, 0);
            let saw = item.map_or_else(|why| why.message(), |item| name(&item));
            say(&format!("item {n}"), saw, since);
        }
        // As a client that keeps what it has walked over.
        let kept: Vec<_> = (1000..1700).map(|row| items.GetItem(row, 0)).collect();
        let since = Instant::now();
        let item = items.GetItem(70_000, 0);
        let saw = item.map_or_else(|why| why.message(), |item| name(&item));
        say("among many", saw, since);
        say("many", kept.iter().flatten().count().to_string(), since);
        let holds: IUIAutomationItemContainerPattern =
            has(&grid, UIA_ItemContainerPatternId).unwrap();
        let wanted = VARIANT::from(BSTR::from("Row 99999"));
        let since = Instant::now();
        let found = holds.FindItemByProperty(None, UIA_NamePropertyId, &wanted);
        let saw = found.map_or_else(|why| why.message(), |found| name(&found));
        say("name", saw, since);
        let all = automation.CreateTrueCondition().unwrap();
        let since = Instant::now();
        let parts = grid.FindAll(TreeScope_Subtree, &all);
        let count = parts.and_then(|parts| parts.Length());
        say("all", count.unwrap_or(-1).to_string(), since);
    }
    std::process::exit(0);
}

fn asks_far(d: &Driver) {
    d.until("the rows come", || d.line("Row 0").is_some());
    let me = std::env::current_exe().unwrap();
    let mut other = std::process::Command::new(me);
    other.args(["far", &(d.hwnd.0 as isize).to_string()]);
    let out = other.output().unwrap();
    let out = String::from_utf8_lossy(&out.stdout).to_string();
    println!("{out}");
    let lines = out.lines().filter_map(|line| line.strip_prefix("FAR "));
    let said: Vec<Vec<&str>> = lines.map(|line| line.split('|').collect()).collect();
    for (what, saw, most) in [
        ("table", "Rows", 2000),
        ("item 0", "Row 50000", 500),
        ("item 1", "Row 99999", 500),
        ("item 2", "Row 12345", 500),
        ("item 3", "Row 50001", 500),
        ("among many", "Row 70000", 500),
        ("many", "700", 500),
        ("name", "Row 99999", 2000),
    ] {
        let line = said.iter().find(|line| line[0] == what);
        let good = line.is_some_and(|line| {
            let took: u64 = line[2].parse().unwrap_or(u64::MAX);
            line[1] == saw && took < most * 1000
        });
        check(what, good, line);
    }
    // Not one for each of the rows there are.
    let all = said.iter().find(|line| line[0] == "all");
    let count = all.and_then(|line| line[1].parse::<i32>().ok());
    check(
        "only what shows",
        count.is_some_and(|n| (20..400).contains(&n)),
        all,
    );
}

pub fn assist_far() {
    with_winui(app(rows), asks_far);
}

fn press_of(row: &Element) -> Option<IUIAutomationInvokePattern> {
    has(row, UIA_InvokePatternId)
}

/// The app itself asks for the press of row `n`, as another program would. Its turn
/// comes once the app is done with what it is doing.
pub(super) fn press_it(n: &str) {
    let automation = desk::automation().unwrap();
    let done = unsafe {
        let root = automation.ElementFromHandle(window("Content").unwrap());
        let kind = VARIANT::from(UIA_DataItemControlTypeId.0);
        let kind = automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &kind);
        let called = VARIANT::from(BSTR::from(format!("Row {n}")));
        let called = automation.CreatePropertyCondition(UIA_NamePropertyId, &called);
        let row = automation.CreateAndCondition(&kind.unwrap(), &called.unwrap());
        let row = (root.unwrap()).FindFirst(TreeScope_Descendants, &row.unwrap());
        row.map(|row| press_of(&row).map(|press| press.Invoke()))
    };
    say(format!("taken {}", matches!(done, Ok(Some(Ok(()))))));
}

fn presses(d: &Driver) {
    d.until("the rows come", || d.line("Row 3").is_some());
    let grid = d.rows_grid();
    let press = |row: &Element| press_of(row).map(|press| unsafe { press.Invoke() });
    let refused = |done: &Option<windows::core::Result<()>>| done.as_ref().map(refusal);
    let went = |what: &str, done: Option<windows::core::Result<()>>| {
        check(what, matches!(done, Some(Ok(()))), &done);
    };
    d.focus("top");
    let (one, three) = (d.line("Row 1").unwrap(), d.line("Row 3").unwrap());
    let at = d.mark();
    went("press a row", press(&three));
    d.ends(
        "it opens",
        at,
        &["focus top false", "activated [3]", "chosen [3]"],
    );
    check("it alone is selected", is_selected(&three), ());
    d.until("and has the keyboard", || d.with_keyboard() == "Row 3");
    let at = d.mark();
    went("again", press(&three));
    d.ends("it opens again", at, &["activated [3]"]);
    let cell = d.parts(&three).swap_remove(0);
    check("its texts have none", press_of(&cell).is_none(), ());
    // One that nobody sees.
    let items: IUIAutomationGridPattern = has(&grid, UIA_GridPatternId).unwrap();
    let far = unsafe { items.GetItem(50_000, 0) }.unwrap();
    let far = d.parent(&far).unwrap();
    let at = d.mark();
    went("one far away", press(&far));
    d.ends("opens too", at, &["activated [50000]", "chosen [50000]"]);
    d.table_app("top 0");

    // What the app does between the press and its turn.
    let between = |what: &str, press: &str, then: &str, lines: &[&str]| {
        let at = d.mark();
        d.table_app_in_one(&[press, then]);
        let did = [format!("did {press}"), format!("did {then}")];
        let mut all = vec!["taken true", &did[0], &did[1]];
        all.extend(lines);
        d.ends(what, at, &all);
    };
    let lines = ["activated [4]", "chosen [4]"];
    between("a row that moves", "press 4", "add 2", &lines);
    between("one that goes", "press 1", "remove 4", &[]);
    let why = refused(&press(&one));
    check("which is gone", why != Some(0), why);
    d.table_app("add 2");
    between("one that is disabled", "press 5", "off 1", &[]);
    let why = refused(&press(&d.line("Row 5").unwrap()));
    check("and offers no press", why.is_none(), why);
    d.table_app("off 0");
    between("a dialog comes", "press 5", "ask", &[]);
    d.until("it asks", || window("Sure?").is_some());
    let why = refused(&press(&d.line("Row 5").unwrap()));
    check("nor behind it", why == Some(0x8004_0200), why);
    let at = d.mark();
    d.answer_in("Sure?", "No");
    d.ends("nor after it", at, &["answered"]);
    let at = d.mark();
    went("but then", press(&d.line("Row 5").unwrap()));
    d.ends("it opens", at, &["activated [5]", "chosen [5]"]);
}

pub fn assist_press() {
    with_winui(app(rows), presses);
}

pub fn assist_press_plain() {
    with_windows(app(rows), presses);
}

/// What builds a row asks for more: 500 for a dialog, 700 for fewer rows, 550 that the
/// table goes.
fn asking_rows() -> View {
    let (count, there, asked) = (signal(1000u32), signal(true), signal(false));
    let cell = move |n: &u32| {
        match n {
            500 if !untrack(|| asked.get()) => {
                asked.set(true);
                let no = AlertButton::new("No").role(ButtonRole::Default);
                show_alert(AlertOptions::new("Sure?").button(no), |_| say("answered"));
            }
            700 => count.set(600),
            550 => there.set(false),
            _ => (),
        }
        Cell::text(format!("Row {n}"))
    };
    around(Dyn::new(move || match there.get() {
        true => Table::new(move || (0..count.get()).collect(), |n: &u32| *n)
            .label("Rows")
            .build_rows(BuildRows::Visible)
            .column(TableColumn::new("name", "Name", cell))
            .into(),
        false => Text::new("No rows").test_id("No rows").into(),
    }))
}

fn asks_while_asked(d: &Driver) {
    d.until("the rows come", || d.line("Row 0").is_some());
    let grid = d.rows_grid();
    let items: IUIAutomationGridPattern = has(&grid, UIA_GridPatternId).unwrap();
    let get = |row: i32| unsafe { items.GetItem(row, 0) }.map(|cell| name(&cell));
    let at = d.mark();
    let row = get(500);
    check("the row", row.as_deref() == Ok("Row 500"), &row);
    d.until("and its dialog", || window("Sure?").is_some());
    let row = get(510);
    check("one behind it", row.as_deref() == Ok("Row 510"), &row);
    d.answer_in("Sure?", "No");
    d.ends("answered once", at, &["answered"]);
    let count = || unsafe { items.CurrentRowCount() };
    check("so many", count() == Ok(1000), count());
    let row = get(700);
    check("one that went while it was asked for", row.is_err(), &row);
    d.until("the others went with it", || count() == Ok(600));
    check("none there", get(700).is_err(), get(700));
    let row = get(599);
    check("the last", row.as_deref() == Ok("Row 599"), &row);
    let row = get(550);
    check("one that the table went with", row.is_err(), &row);
    d.until("no table", || {
        desk::find(&d.automation, &d.root, "No rows").is_ok()
    });
    check("nor rows", get(1).is_err(), get(1));
    let at = d.mark();
    d.click("last");
    d.ends("the app goes on", at, &["clicked last"]);
}

pub fn assist_asks() {
    with_winui(app(asking_rows), asks_while_asked);
}

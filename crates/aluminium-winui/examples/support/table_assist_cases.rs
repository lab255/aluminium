//! `content_probe table-assist`, `table-assist-list` and `table-assist-cells`: what
//! another program reads of a native table, and does with it, as a screen reader would.
//! The first two are there with `-plain` too, the same with the controls of Windows,
//! whose answers count.

use aluminium_core::components::content::{Activation, ListStyle};
use aluminium_windows::WindowsBackend;
use windows::core::BSTR;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;

use super::table_cases::{around, list, table, State};
use super::*;

type Element = IUIAutomationElement;

const MANY: u32 = 100_000;

fn with_winui(app: App, drive: fn(&Driver)) {
    let done = run(app, WinUiBackend::new().with_tables(), drive);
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

pub fn assist_plain() {
    with_windows(app(rows), reads);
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

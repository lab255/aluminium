//! The press of a drawn table's rows through UI Automation (`table/uia.rs`).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use aluminium_core::components::content::{Cell as Content, Table, TableColumn, TableColumnWidth};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{Event, Mutation, Prop, WidgetId, WidgetKind};
use aluminium_core::AccessibilityActions as Actions;

use super::asked::What;
use super::driver::Win32TestDriver;
use super::tests::{nth, serial, start, window, SETTLE};
use super::tests_midway::{close_notice, midway, notice, Answer, Midway};
use super::tests_refused_changes::{element, send};
use super::Win32Content;

use windows::core::Interface;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::{GetWindow, BM_CLICK, GW_CHILD};

/// The rows in `keys`, of which `off` is disabled; `said` has what the app is
/// told.
fn machines(
    keys: Signal<Vec<u32>>,
    off: Signal<Option<u32>>,
    said: Signal<Vec<Vec<u32>>>,
) -> Table<(u32, bool), u32> {
    type Row = (u32, bool);
    let items = move || -> Vec<Row> {
        let is_off = |key: u32| Some(key) == off.get();
        keys.get()
            .into_iter()
            .map(|key| (key, is_off(key)))
            .collect()
    };
    Table::new(items, |row: &Row| row.0)
        .label("Machines")
        .column(TableColumn::new("name", "Name", |row: &Row| {
            Content::text(format!("Machine {}", row.0))
        }))
        .column(TableColumn::new("cpu", "CPU", |row: &Row| {
            Content::text(format!("{}%", row.0))
        }))
        .disabled(|row: &Row| row.1)
        .selection(signal(None))
        .on_activate(move |rows| said.update(|all| all.push(rows)))
}

struct On {
    driver: Win32TestDriver,
    id: WidgetId,
    keys: Signal<Vec<u32>>,
    off: Signal<Option<u32>>,
    said: Signal<Vec<Vec<u32>>>,
}

/// The rows 0 to 4, and 3 is disabled.
fn on() -> On {
    let (keys, off, said) = (
        signal((0..5).collect()),
        signal(Some(3)),
        signal(Vec::new()),
    );
    let mut driver = start(window(move || machines(keys, off, said).into()));
    driver.pump(SETTLE);
    driver.take_events();
    let id = nth(&driver, WidgetKind::Table, 0);
    On {
        driver,
        id,
        keys,
        off,
        said,
    }
}

impl On {
    fn row(&self, index: u32) -> IRawElementProviderSimple {
        super::table::uia::row(&self.driver.session().shared, self.id, index).expect("a row")
    }

    fn offer(&mut self, actions: Actions) {
        let prop = Prop::AccessibilityActions(actions);
        let set = Mutation::SetProp { id: self.id, prop };
        self.driver
            .apply_mutations(vec![set])
            .expect("it is applied");
    }

    /// What the app changed is there.
    fn flush(&mut self) {
        let batch = self.driver.core().flush();
        self.driver.apply_mutations(batch).expect("it is applied");
        super::dispatch::pump(&self.driver.session().shared.shell.shared);
        self.driver.pump(SETTLE);
    }

    /// The rows that were pressed since, by their index, and what the app was
    /// told.
    fn pressed(&mut self) -> (Vec<u32>, Vec<Vec<u32>>) {
        self.driver.pump(SETTLE);
        let of = |event: Event| match event {
            Event::RowPressed { row, .. } => Some(row.index),
            _ => None,
        };
        let pressed = self.driver.take_events().into_iter().filter_map(of);
        (pressed.collect(), self.said.get_untracked())
    }
}

/// The first of three columns sorts, and the last one is wider than the window.
fn three_columns(header: bool) -> View {
    let text = |n: &u32| Content::text(format!("Machine {n}"));
    let share = |n: &u32| Content::text(format!("{n}%"));
    let far = TableColumn::new("far", "Far", |_: &u32| Content::text("x"));
    Table::new(|| (0..5).collect(), |n: &u32| *n)
        .column(TableColumn::new("name", "Name", text).sort_by(u32::cmp))
        .column(TableColumn::new("cpu", "CPU", share))
        .column(far.width(TableColumnWidth::Fixed(900.0.into())))
        .header(header)
        .into()
}

/// A column's title is a part of the table, and what a client gets for a cell and for
/// the table. One that sorts is pressed as by a click.
#[test]
fn a_cell_has_the_title_of_its_column() {
    let _serial = serial();
    let mut driver = start(window(|| three_columns(true)));
    driver.pump(SETTLE);
    let id = nth(&driver, WidgetKind::Table, 0);
    let root = element(driver.hwnd(id).unwrap(), None);
    // SAFETY: plain calls on live objects (here and below).
    let name = |element: &IUIAutomationElement| unsafe { element.CurrentName() }.unwrap();
    let kind = |element: &IUIAutomationElement| unsafe { element.CurrentControlType() }.unwrap();
    let all = |found: IUIAutomationElementArray| -> Vec<IUIAutomationElement> {
        let count = unsafe { found.Length() }.unwrap();
        (0..count)
            .map(|n| unsafe { found.GetElement(n) }.unwrap())
            .collect()
    };
    let names = |all: &[IUIAutomationElement]| -> Vec<String> {
        all.iter().map(|one| name(one).to_string()).collect()
    };
    let table: IUIAutomationTablePattern =
        unsafe { root.GetCurrentPatternAs(UIA_TablePatternId) }.unwrap();
    let grid: IUIAutomationGridPattern =
        unsafe { root.GetCurrentPatternAs(UIA_GridPatternId) }.unwrap();
    let titles = || all(unsafe { table.GetCurrentColumnHeaders() }.unwrap());
    let of_cell = |column: i32| {
        let cell = unsafe { grid.GetItem(1, column) }.unwrap();
        let cell: IUIAutomationTableItemPattern =
            unsafe { cell.GetCurrentPatternAs(UIA_TableItemPatternId) }.unwrap();
        names(&all(unsafe { cell.GetCurrentColumnHeaderItems() }.unwrap()))
    };
    let heads = titles();
    assert_eq!(names(&heads), ["Name", "CPU", "Far"]);
    assert_eq!([of_cell(0), of_cell(1)], [["Name"], ["CPU"]]);

    // Where they are, and the way to them.
    let client: IUIAutomation =
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }.unwrap();
    let walker = unsafe { client.ControlViewWalker() }.unwrap();
    let header = unsafe { walker.GetFirstChildElement(&root) }.unwrap();
    assert_eq!(kind(&header), UIA_HeaderControlTypeId);
    let row = unsafe { walker.GetNextSiblingElement(&header) }.unwrap();
    assert_eq!(name(&row), "Machine 0");
    let back = unsafe { walker.GetPreviousSiblingElement(&row) }.unwrap();
    assert!(unsafe { client.CompareElements(&back, &header) }
        .unwrap()
        .as_bool());
    let mut next = unsafe { walker.GetFirstChildElement(&header) };
    for head in &heads {
        let on = next.unwrap();
        assert_eq!(kind(&on), UIA_HeaderItemControlTypeId);
        assert!(unsafe { client.CompareElements(&on, head) }
            .unwrap()
            .as_bool());
        next = unsafe { walker.GetNextSiblingElement(&on) };
    }
    let place = |of: &IUIAutomationElement| unsafe { of.CurrentBoundingRectangle() }.unwrap();
    let (around, over, cpu) = (place(&root), place(&header), place(&heads[1]));
    assert!(over.top >= around.top && (over.bottom - place(&row).top).abs() <= 1);
    assert!(place(&heads[2]).right <= around.right, "one that is cut");
    let middle = POINT {
        x: (cpu.left + cpu.right) / 2,
        y: (cpu.top + cpu.bottom) / 2,
    };
    let found = unsafe { client.ElementFromPoint(middle) }.unwrap();
    assert_eq!(name(&found), "CPU");

    // Each can have the keyboard.
    let has =
        |of: &IUIAutomationElement| unsafe { of.CurrentHasKeyboardFocus() }.unwrap().as_bool();
    let can = |of: &IUIAutomationElement| {
        unsafe { of.CurrentIsKeyboardFocusable() }
            .unwrap()
            .as_bool()
    };
    assert!(heads.iter().all(can) && !can(&header));
    assert!(!heads.iter().any(has));

    // One that sorts is pressed, and the other has no press.
    let press = |of: &IUIAutomationElement| unsafe {
        of.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
    };
    assert!(press(&heads[1]).is_err());
    driver.take_events();
    unsafe { press(&heads[0]).unwrap().Invoke() }.expect("it is taken");
    driver.pump(SETTLE);
    let sorts = |event: &Event| matches!(event, Event::SortRequested { id: on, .. } if *on == id);
    assert_eq!(driver.take_events().iter().filter(|e| sorts(e)).count(), 1);

    // Then it is what has it.
    unsafe { heads[1].SetFocus() }.expect("it is taken");
    driver.pump(SETTLE);
    assert_eq!(driver.focused(), Some(id));
    assert_eq!([0, 1, 2].map(|n| has(&heads[n])), [false, true, false]);
    let now = unsafe { client.GetFocusedElement() }.unwrap();
    assert_eq!(name(&now), "CPU");
    unsafe { row.SetFocus() }.expect("it is taken");
    driver.pump(SETTLE);
    assert!(has(&row) && !heads.iter().any(has));
}

#[test]
fn a_table_without_a_header_has_no_titles() {
    let _serial = serial();
    let mut driver = start(window(|| three_columns(false)));
    driver.pump(SETTLE);
    let id = nth(&driver, WidgetKind::Table, 0);
    let root = element(driver.hwnd(id).unwrap(), None);
    // SAFETY: plain calls on live objects.
    unsafe {
        let table: IUIAutomationTablePattern =
            root.GetCurrentPatternAs(UIA_TablePatternId).unwrap();
        let titles = table.GetCurrentColumnHeaders().unwrap();
        assert_eq!(titles.Length(), Ok(0));
        let client: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
        let walker = client.ControlViewWalker().unwrap();
        let first = walker.GetFirstChildElement(&root).unwrap();
        assert_eq!(first.CurrentName().unwrap(), "Machine 0");
    }
}

/// What the app calls a table, and the rows that are selected as another is added by a
/// client that gives it the focus first. The body is not among what a client walks to.
#[test]
fn a_table_has_its_name_and_keeps_its_selection() {
    let _serial = serial();
    let chosen = signal(vec![]);
    let mut driver = start(window(move || {
        Table::new(|| (0..5).collect(), |n: &u32| *n)
            .label("Machines")
            .column(TableColumn::new("name", "Name", |n: &u32| {
                Content::text(format!("Machine {n}"))
            }))
            .multi_selection(chosen)
            .into()
    }));
    driver.pump(SETTLE);
    let id = nth(&driver, WidgetKind::Table, 0);
    let hwnd = driver.hwnd(id).unwrap();
    // SAFETY: plain calls on live objects (here and below).
    let name = |element: &IUIAutomationElement| unsafe { element.CurrentName() }.unwrap();
    assert_eq!(name(&element(hwnd, None)), "Machines");
    let body = unsafe { GetWindow(hwnd, GW_CHILD) }.expect("the body");
    let shown = unsafe { element(body, None).CurrentIsControlElement() };
    assert_eq!(shown.map(|shown| shown.as_bool()), Ok(false));
    let item = |n: u32| -> IUIAutomationSelectionItemPattern {
        let row = element(hwnd, Some(&format!("Machine {n}")));
        unsafe { row.GetCurrentPatternAs(UIA_SelectionItemPatternId) }.unwrap()
    };
    unsafe { item(1).Select() }.expect("it is taken");
    driver.pump(SETTLE);
    unsafe { item(3).AddToSelection() }.expect("it is taken");
    driver.pump(SETTLE);
    assert_eq!(chosen.get_untracked(), [1, 3]);
    unsafe { item(1).RemoveFromSelection() }.expect("it is taken");
    driver.pump(SETTLE);
    assert_eq!(chosen.get_untracked(), [3]);
}

/// Row `index` of table `id` is asked for; the message that says so, to be sent.
fn accepted(shared: &Rc<Win32Content>, id: WidgetId, index: u32) -> usize {
    let key = super::table::uia::key_at(shared, id, index).expect("a row");
    super::asked::accept(shared, id, What::Row(key))
}

fn arrives(hwnd: HWND, number: usize) {
    send(hwnd, super::window::asked_message(), number, 0);
}

fn pattern(row: &IRawElementProviderSimple) -> Option<IInvokeProvider> {
    // SAFETY: a plain call on a live object.
    let its = unsafe { row.GetPatternProvider(UIA_InvokePatternId) };
    its.ok()?.cast().ok()
}

/// The code a press is refused with; `None`: it was taken.
fn press(its: &IInvokeProvider) -> Option<u32> {
    // SAFETY: a plain call on a live object.
    let result = unsafe { its.Invoke() };
    result.err().map(|e| e.code().0 as u32)
}

/// A client finds the press on an enabled row, not on a cell, and the row is
/// selected and activated, with the focus on the table.
#[test]
fn a_client_presses_a_row() {
    let _serial = serial();
    let (keys, off, said) = (signal(vec![0, 1, 2]), signal(Some(2)), signal(Vec::new()));
    let mut driver = start(window(move || {
        let table = machines(keys, off, said);
        Column::new().child(TextInput::new()).child(table).into()
    }));
    driver.pump(SETTLE);
    let field = nth(&driver, WidgetKind::TextInput, 0);
    let table = nth(&driver, WidgetKind::Table, 0);
    driver.perform(field, NativeAction::Focus);
    driver.pump(SETTLE);
    let hwnd = driver.hwnd(table).unwrap();
    let invoke = |name: &str| {
        let element = element(hwnd, Some(name));
        // SAFETY: a plain call on a live object.
        unsafe { element.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) }
    };
    assert!(invoke("Machine 2").is_err(), "it is disabled");
    assert!(invoke("1%").is_err(), "a cell");
    let its = invoke("Machine 1").expect("the press of a row");
    // SAFETY: as above.
    unsafe { its.Invoke() }.expect("it is taken");
    driver.pump(Duration::from_millis(300));
    assert_eq!(said.get_untracked(), [[1]]);
    assert_eq!(driver.focused(), Some(table));
    let selection = driver.table_selection(table).unwrap();
    assert_eq!((selection.ranges.len(), selection.lead), (1, Some(1)));
}

/// What a client keeps from before is refused when the row has it no more.
#[test]
fn a_kept_press_is_refused_when_it_is_over() {
    let _serial = serial();
    let mut on = on();
    let its = pattern(&on.row(1)).expect("the press");
    assert!(pattern(&on.row(3)).is_none(), "it is disabled");
    on.offer(Actions::NONE);
    assert!(pattern(&on.row(1)).is_none(), "the table offers nothing");
    assert_eq!(press(&its), Some(UIA_E_INVALIDOPERATION));
    on.offer(Actions::PRESS);
    on.off.set(Some(1));
    on.flush();
    assert_eq!(press(&its), Some(UIA_E_ELEMENTNOTENABLED));
    on.off.set(None);
    on.keys.set(vec![0, 2]);
    on.flush();
    assert_eq!(press(&its), Some(UIA_E_ELEMENTNOTAVAILABLE));
    assert_eq!(on.pressed(), (vec![], vec![]));
}

/// A press that was taken is done on its row, where that is by then, or not at
/// all.
#[test]
fn an_accepted_press_is_checked_as_it_comes() {
    let _serial = serial();
    type Change = fn(&mut On);
    let changes: [(&str, Change, Option<u32>); 6] = [
        ("nothing", |_| {}, Some(1)),
        ("it moved", |on| on.keys.set(vec![4, 0, 1]), Some(2)),
        ("it is gone", |on| on.keys.set(vec![0, 2]), None),
        ("it is disabled", |on| on.off.set(Some(1)), None),
        ("another is disabled", |on| on.off.set(Some(2)), Some(1)),
        ("it is withdrawn", |on| on.offer(Actions::NONE), None),
    ];
    for (what, change, index) in changes {
        let mut on = on();
        let number = accepted(&on.driver.session().shared.clone(), on.id, 1);
        change(&mut on);
        on.flush();
        arrives(on.driver.hwnd(on.id).unwrap(), number);
        let said = index.map(|_| vec![1]);
        let expected = (Vec::from_iter(index), Vec::from_iter(said));
        assert_eq!(on.pressed(), expected, "{what}");
    }
}

fn table_in(on: &Midway) -> WidgetId {
    nth(&on.driver, WidgetKind::Table, 0)
}

/// Behind a dialog the press is refused, and one that was taken before the
/// dialog came is not done, though it is gone by then.
#[test]
fn a_press_does_not_come_past_a_dialog() {
    let _serial = serial();
    let said = signal(Vec::new());
    let mut on = midway(move || machines(signal(vec![0, 1]), signal(None), said).into());
    let id = table_in(&on);
    let shared = on.driver.session().shared.clone();
    let its = pattern(&super::table::uia::row(&shared, id, 1).unwrap()).expect("the press");
    on.open();
    assert_eq!(press(&its), Some(UIA_E_ELEMENTNOTENABLED));
    on.close();
    let hwnd = on.driver.hwnd(id).unwrap();
    for dialog in [true, false] {
        let number = accepted(&shared, id, 1);
        if dialog {
            on.open();
            on.close();
        }
        arrives(hwnd, number);
        on.driver.run_for(Duration::from_millis(300));
        let times = usize::from(!dialog);
        assert_eq!(said.get_untracked(), vec![vec![1]; times], "{dialog}");
    }
}

/// The press waits for its turn while the app answers a click by a dialog, and
/// is not told after it.
#[test]
fn a_press_that_waits_as_the_dialog_comes_is_not_told() {
    let _serial = serial();
    for answer in Answer::ALL {
        let said = signal(Vec::new());
        type Ask = Box<dyn Fn()>;
        let ask: Rc<RefCell<Option<Ask>>> = Default::default();
        let asks = ask.clone();
        let mut on = midway(move || {
            let asks = asks.clone();
            let go = Button::new("Go").on_click(move || {
                asks.borrow().as_ref().expect("a row")();
                answer.give();
            });
            let table = machines(signal(vec![0, 1]), signal(None), said);
            Column::new().child(table).child(go).into()
        });
        let (shared, id) = (on.driver.session().shared.clone(), table_in(&on));
        let hwnd = on.driver.hwnd(id).unwrap();
        ask.replace(Some(Box::new(move || {
            // Its message is there before the app has given its answer.
            arrives(hwnd, accepted(&shared, id, 1));
        })));
        let go = nth(&on.driver, WidgetKind::Button, 0);
        on.driver.perform(go, NativeAction::Click);
        on.driver.run_for(Duration::from_millis(300));
        answer.was_given(&on, "a table");
        let times = usize::from(!answer.comes());
        assert_eq!(said.get_untracked(), vec![vec![1]; times], "{answer:?}");
    }
}

/// A check box's change and the press wait as the dialog comes, and the app
/// closes it at the change: the press, whose turn is after, is not told.
#[test]
fn a_press_that_waits_is_not_told_past_a_dialog_that_has_gone() {
    let _serial = serial();
    for comes in [false, true] {
        let said = signal(Vec::new());
        type Ask = Box<dyn Fn()>;
        let ask: Rc<RefCell<Option<Ask>>> = Default::default();
        let asks = ask.clone();
        let mut on = midway(move || {
            let asks = asks.clone();
            let check = Checkbox::new("Check").on_toggle(|_| close_notice());
            let go = Button::new("Go").on_click(move || {
                asks.borrow().as_ref().expect("what waits")();
                if comes {
                    notice();
                }
            });
            let table = machines(signal(vec![0, 1]), signal(None), said);
            let column = Column::new().child(check).child(go);
            column.child(table).into()
        });
        let (shared, id) = (on.driver.session().shared.clone(), table_in(&on));
        let hwnd = on.driver.hwnd(id).unwrap();
        let check = on.hwnd(WidgetKind::Checkbox, 0);
        ask.replace(Some(Box::new(move || {
            send(check, BM_CLICK, 0, 0);
            arrives(hwnd, accepted(&shared, id, 1));
        })));
        on.driver.take_events();
        let go = nth(&on.driver, WidgetKind::Button, 0);
        on.driver.perform(go, NativeAction::Click);
        on.driver.run_for(Duration::from_millis(300));
        let events = on.driver.take_events();
        let toggled = |e: &Event| matches!(e, Event::Toggled { .. });
        assert!(events.iter().any(toggled), "{comes}: {events:?}");
        assert!(on.modals_are_gone(), "{comes}");
        let times = usize::from(!comes);
        assert_eq!(said.get_untracked(), vec![vec![1]; times], "{comes}");
    }
}

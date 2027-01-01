//! What assistive technology does with the rows of a composed list
//! (`Prop::AccessibilityActions`): `AXPress`, and `AXSelected` that can be
//! set.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use aluminium_core::components::content::{BuildRows, List, ListRow, Table, TableColumn};
use aluminium_core::inspect::{BackendTestDriver, NativeAction};
use aluminium_core::prelude::*;
use aluminium_core::protocol::AccessibilityRole;
use aluminium_core::view::{show_modal_overlay, OverlayHandle, OverlayPlacement};
use aluminium_core::{show_alert, AlertOptions, WidgetId, WidgetKind, WindowId};
use aluminium_core::{AccessibilityAction as Action, AccessibilityActions as Actions};
use aluminium_macos::MacosTestDriver;
use objc2::rc::Retained;
use objc2::sel;
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityStaticTextRole, NSTableCellView, NSTableView, NSView,
};

use super::behind::inside;
use super::common::{driver, find_text, make_key, only, SETTLE};
use super::focus::{labelled, place};

pub const TESTS: &[(&str, fn())] = &[
    (
        "assist::a_row_is_selected_and_pressed",
        a_row_is_selected_and_pressed,
    ),
    (
        "assist::selecting_in_a_native_table_leaves_the_focus",
        selecting_in_a_native_table_leaves_the_focus,
    ),
    (
        "assist::a_row_offers_what_its_list_does",
        a_row_offers_what_its_list_does,
    ),
    (
        "assist::rows_are_added_and_removed",
        rows_are_added_and_removed,
    ),
    ("assist::what_is_behind_refuses", what_is_behind_refuses),
    ("assist::what_is_offered_follows", what_is_offered_follows),
    (
        "assist::a_press_comes_after_the_commit",
        a_press_comes_after_the_commit,
    ),
    (
        "assist::a_group_that_offers_is_an_element",
        a_group_that_offers_is_an_element,
    ),
    (
        "assist::a_native_row_is_pressed_by_its_text",
        a_native_row_is_pressed_by_its_text,
    ),
    (
        "assist::a_native_press_is_offered_while_it_does_something",
        a_native_press_is_offered_while_it_does_something,
    ),
    (
        "assist::a_native_press_under_a_dialog_is_refused",
        a_native_press_under_a_dialog_is_refused,
    ),
];

thread_local! {
    static SHOWN: RefCell<Option<OverlayHandle>> = const { RefCell::new(None) };
    static ACTIVATED: RefCell<Vec<Vec<u32>>> = const { RefCell::new(Vec::new()) };
}

fn boot(content: impl Fn() -> View + 'static) -> MacosTestDriver {
    ACTIVATED.take();
    driver(App::new().window(Window::new("Assist", content).size(300.0, 300.0)))
}

/// The rows 1 to 3, and 3 is disabled.
fn rows(list: impl Fn(List<u32, u32>) -> List<u32, u32>) -> View {
    let row = |n: &u32| ListRow::new(format!("Row {n}")).disabled(*n == 3);
    let rows = List::new(|| vec![1, 2, 3], |n| *n, row);
    list(rows.build_rows(BuildRows::All)).into()
}

fn activates(list: List<u32, u32>) -> List<u32, u32> {
    list.on_activate(|keys| ACTIVATED.with_borrow_mut(|all| all.push(keys)))
}

fn view(driver: &MacosTestDriver, label: &str) -> Retained<NSView> {
    driver.view(labelled(driver, label)).expect("its view")
}

/// Whether assistive technology may press it, and may set `AXSelected`.
fn offered(view: &NSView) -> (bool, bool) {
    // SAFETY: any selector may be asked about.
    unsafe {
        (
            view.isAccessibilitySelectorAllowed(sel!(accessibilityPerformPress)),
            view.isAccessibilitySelectorAllowed(sel!(setAccessibilitySelected:)),
        )
    }
}

fn a_row_offers_what_its_list_does() {
    let of = |list: fn(List<u32, u32>) -> List<u32, u32>, row: &str| {
        let driver = boot(move || rows(list));
        offered(&view(&driver, row))
    };
    let both = |list: List<u32, u32>| activates(list.selection(signal(None)));
    assert_eq!(of(|list| list, "Row 1"), (false, false));
    assert_eq!(of(activates, "Row 1"), (true, false));
    assert_eq!(of(|l| l.selection(signal(None)), "Row 1"), (false, true));
    let many = |list: List<u32, u32>| list.multi_selection(signal(vec![]));
    assert_eq!(of(many, "Row 1"), (false, true));
    assert_eq!(of(both, "Row 1"), (true, true));
    assert_eq!(of(both, "Row 3"), (false, false), "it is disabled");
}

/// Selecting leaves the keyboard focus where it is; a press selects,
/// activates and takes the focus, as a click does.
fn a_row_is_selected_and_pressed() {
    let mut driver = boot(|| {
        let selected = signal(None);
        let list = rows(move |list| activates(list.selection(selected).label("list")));
        let said = Text::dynamic(move || format!("{:?}", selected.get()));
        let field = TextInput::new().a11y_label("field");
        Column::new().child(field).child(said).child(list).into()
    });
    let window = make_key(&mut driver, WindowId(1));
    let field = labelled(&driver, "field");
    driver.perform(field, NativeAction::Focus);
    driver.pump(SETTLE);
    let two = view(&driver, "Row 2");
    two.setAccessibilitySelected(true);
    driver.pump(SETTLE);
    find_text(&driver, "Some(2)");
    assert!(two.isAccessibilitySelected());
    assert_eq!(place(&driver, &window), "field", "the focus stays");
    assert_eq!(ACTIVATED.take(), [[0; 0]; 0]);
    // A selection of one is not emptied from here.
    two.setAccessibilitySelected(false);
    driver.pump(SETTLE);
    find_text(&driver, "Some(2)");
    assert!(two.isAccessibilitySelected());
    let one = view(&driver, "Row 1");
    assert!(one.accessibilityPerformPress());
    driver.pump(SETTLE);
    find_text(&driver, "Some(1)");
    assert!(one.isAccessibilitySelected() && !two.isAccessibilitySelected());
    assert_eq!(ACTIVATED.take(), [[1]]);
    assert_eq!(place(&driver, &window), "list");
}

/// What the test above holds a composed list to.
fn selecting_in_a_native_table_leaves_the_focus() {
    let mut driver = boot(|| {
        let selected = signal(None);
        let name = |n: &u32| aluminium_core::components::content::Cell::text(format!("Row {n}"));
        let table = Table::new(|| vec![1u32, 2, 3], |n| *n)
            .column(TableColumn::new("name", "Name", name))
            .selection(selected);
        let said = Text::dynamic(move || format!("{:?}", selected.get()));
        let field = TextInput::new().a11y_label("field");
        let table = Column::new().height(160.0).child(table);
        Column::new().child(field).child(said).child(table).into()
    });
    let window = make_key(&mut driver, WindowId(1));
    driver.perform(labelled(&driver, "field"), NativeAction::Focus);
    driver.pump(SETTLE);
    let table = driver.view(only(&driver, WidgetKind::Table)).unwrap();
    let table: Retained<NSTableView> = inside(&table).expect("a table");
    let all = table.accessibilityRows().expect("its rows");
    let second = objc2_foundation::NSArray::from_retained_slice(&[all.objectAtIndex(1)]);
    // SAFETY: rows of this table.
    unsafe { table.setAccessibilitySelectedRows(Some(&second)) };
    driver.pump(SETTLE);
    find_text(&driver, "Some(2)");
    assert_eq!(place(&driver, &window), "field");
}

/// `AXSelected` is of the one row: where several may be selected, setting it
/// adds the row and clearing it removes the row, and the others stay.
fn rows_are_added_and_removed() {
    let mut driver = boot(|| {
        let selected = signal(vec![]);
        let list = rows(move |list| list.multi_selection(selected));
        let said = Text::dynamic(move || format!("{:?}", selected.get()));
        Column::new().child(said).child(list).into()
    });
    let steps = [(2, true, "[2]"), (1, true, "[1, 2]"), (2, false, "[1]")];
    for (row, on, then) in steps {
        view(&driver, &format!("Row {row}")).setAccessibilitySelected(on);
        driver.pump(SETTLE);
        find_text(&driver, then);
    }
    let two = labelled(&driver, "Row 2");
    driver
        .perform_accessibility(two, Action::Select)
        .expect_err("not alone");
}

/// Behind a dialog a row does nothing, and it does again once that has gone.
fn what_is_behind_refuses() {
    let mut driver = boot(|| {
        let selected = signal(None);
        let cover = Button::new("Cover").on_click(|| {
            let over = || Text::new("Over").into();
            SHOWN.set(Some(show_modal_overlay(OverlayPlacement::Center, over)));
        });
        let list = rows(move |list| activates(list.selection(selected)));
        let said = Text::dynamic(move || format!("{:?}", selected.get()));
        Column::new().child(cover).child(said).child(list).into()
    });
    let cover = find_text(&driver, "Cover");
    driver.perform(cover, NativeAction::Click);
    driver.pump(SETTLE);
    let two = view(&driver, "Row 2");
    assert!(!two.accessibilityPerformPress());
    two.setAccessibilitySelected(true);
    driver.pump(SETTLE);
    find_text(&driver, "None");
    assert!(!two.isAccessibilitySelected());
    assert_eq!(ACTIVATED.take(), [[0; 0]; 0]);
    let close = || SHOWN.take().expect("it is shown").close();
    driver.core().handle().run_on_ui(close).expect("it closes");
    driver.pump(SETTLE);
    assert!(two.accessibilityPerformPress());
    driver.pump(SETTLE);
    assert_eq!(ACTIVATED.take(), [[2]]);
}

/// An app's own surface: what is offered is what the app offers now, and a
/// press is an action where it offers one, else the click of a clickable one.
/// The app's own state is shown and is nobody's action.
fn what_is_offered_follows() {
    thread_local! {
        static OFFERS: Cell<Option<Signal<Actions>>> = const { Cell::new(None) };
        static HEARD: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }
    let say = |what: String| HEARD.with_borrow_mut(|heard| heard.push(what));
    let mut driver = boot(move || {
        let offers = signal(Actions::NONE);
        OFFERS.set(Some(offers));
        let surface = Surface::new()
            .height(40.0)
            .a11y_label("Own")
            .a11y_selected(move || offers.get().offers(Action::Select))
            .on_click(move || say("click".into()));
        surface
            .a11y_actions(
                move || offers.get(),
                move |action| say(format!("{action:?}")),
            )
            .into()
    });
    let own = view(&driver, "Own");
    let id: WidgetId = labelled(&driver, "Own");
    let steps = [
        (Actions::NONE, (true, false), "click"),
        (Actions::PRESS, (true, false), "Press"),
        (Actions::PRESS | Actions::SELECT, (true, true), "Press"),
        (Actions::NONE, (true, false), "click"),
    ];
    for (actions, offers, heard) in steps {
        let set = move || OFFERS.get().unwrap().set(actions);
        driver.core().handle().run_on_ui(set).expect("it runs");
        driver.pump(SETTLE);
        assert_eq!(offered(&own), offers, "{actions:?}");
        assert_eq!(own.isAccessibilitySelected(), offers.1, "{actions:?}");
        assert_eq!(HEARD.take(), [""; 0], "the app's own doing");
        driver.perform_accessibility(id, Action::Press).unwrap();
        assert_eq!(HEARD.take(), [heard], "{actions:?}");
    }
}

/// A field commits what was typed as it loses the focus, and the app may
/// answer that with a dialog: a press of a row comes after both.
fn a_press_comes_after_the_commit() {
    for opens in [false, true] {
        let value = signal(1.0);
        let read: Rc<RefCell<Vec<f64>>> = Rc::default();
        let reads = read.clone();
        let mut driver = boot(move || {
            let field = NumberInput::new(0.0, 100.0)
                .value(move || value.get())
                .on_change(move |to| {
                    value.set(to);
                    let over = || Text::new("Over").into();
                    if opens {
                        SHOWN.set(Some(show_modal_overlay(OverlayPlacement::Center, over)));
                    }
                });
            let reads = reads.clone();
            let list = rows(move |list| {
                let reads = reads.clone();
                list.on_activate(move |_| reads.borrow_mut().push(value.get_untracked()))
            });
            Column::new().child(field).child(list).into()
        });
        let window = make_key(&mut driver, WindowId(1));
        let field = driver.input_view(only(&driver, WidgetKind::NumberInput));
        // (That selects what it holds.)
        window.makeFirstResponder(Some(&field.expect("its field")));
        super::focus::press(&mut driver, &window, "7", 26, super::focus::PLAIN);
        assert_eq!(value.get_untracked(), 1.0, "it is typed, not committed");
        assert!(view(&driver, "Row 1").accessibilityPerformPress());
        driver.run_for(Duration::from_millis(500));
        assert_eq!(value.get_untracked(), 7.0, "a dialog: {opens}");
        let expected: &[f64] = if opens { &[] } else { &[7.0] };
        assert_eq!(*read.borrow(), expected, "a dialog: {opens}");
        assert_eq!(SHOWN.take().is_some(), opens);
    }
}

/// A group that only offers an action is something: its text does not stand in
/// its place.
fn a_group_that_offers_is_an_element() {
    let driver = boot(|| {
        let group = |actions, inside: &str| {
            Surface::new()
                .a11y_role(AccessibilityRole::Group)
                .a11y_actions(move || actions, |_| {})
                .child(Text::new(inside.to_string()))
        };
        let offers = group(Actions::PRESS, "offers");
        Column::new()
            .child(offers)
            .child(group(Actions::NONE, "nothing"))
            .into()
    });
    let surface = |id: &WidgetId| {
        let shown = driver.snapshot(*id);
        shown.is_some_and(|s| s.kind == WidgetKind::Surface)
    };
    let surfaces = driver.widget_ids().into_iter().filter(surface);
    let there: Vec<bool> = surfaces
        .map(|id| driver.view(id).expect("its view").isAccessibilityElement())
        .collect();
    assert_eq!(there, [true, false], "{}", driver.a11y_tree());
    assert_eq!(driver.a11y_tree().matches("  group").count(), 1);
}

/// The rows 0 to 2, of which `off` is disabled, in a table with a detail under
/// the name, or in a list.
fn native_rows(columns: bool, off: Signal<u32>) -> View {
    type Row = (u32, bool);
    let items = move || (0..3).map(|i| (i, i == off.get())).collect::<Vec<Row>>();
    let name = |row: &Row| format!("Machine {}", row.0);
    let tells = |keys| ACTIVATED.with_borrow_mut(|all| all.push(keys));
    let rows: View = if columns {
        use aluminium_core::components::content::Cell;
        Table::new(items, |row: &Row| row.0)
            .label("list")
            .column(TableColumn::new("name", "Name", move |row: &Row| {
                Cell::text(name(row)).detail("here")
            }))
            .column(TableColumn::new("cpu", "CPU", |row: &Row| {
                Cell::number(format!("{}%", row.0))
            }))
            .disabled(|row: &Row| row.1)
            .selection(signal(None))
            .on_activate(tells)
            .into()
    } else {
        let row = move |row: &Row| ListRow::new(name(row)).disabled(row.1);
        List::new(items, |row: &Row| row.0, row)
            .label("list")
            .selection(signal(None))
            .build_rows(BuildRows::Visible)
            .on_activate(tells)
            .into()
    };
    Column::new().height(200.0).child(rows).into()
}

/// Every text of an enabled row takes the press, and the row is selected and
/// activated once, with the focus on the table. A cell offers none: a client
/// that presses one is told that it failed, though it did not.
fn a_native_row_is_pressed_by_its_text() {
    for columns in [true, false] {
        let mut driver = boot(move || {
            let field = TextInput::new().a11y_label("field");
            let rows = native_rows(columns, signal(2));
            Column::new().child(field).child(rows).into()
        });
        let window = make_key(&mut driver, WindowId(1));
        driver.perform(labelled(&driver, "field"), NativeAction::Focus);
        driver.pump(SETTLE);
        let id = only(&driver, WidgetKind::Table);
        let texts: &[&str] = match columns {
            true => &["Machine 1", "here", "1%"],
            false => &["Machine 1"],
        };
        assert_eq!(driver.table_presses(id, 1).unwrap(), texts);
        assert_eq!(driver.table_presses(id, 2).unwrap(), [""; 0]);
        let table = driver.view(id).unwrap();
        let table: Retained<NSTableView> = inside(&table).expect("a table");
        let cell = table.viewAtColumn_row_makeIfNecessary(0, 1, false);
        let cell = cell.expect("a cell").downcast::<NSTableCellView>();
        let cell = cell.expect("a cell view");
        // SAFETY: an outlet the cell sets itself.
        let text = unsafe { cell.textField() }.expect("its text");
        // SAFETY: an AppKit constant.
        let role = unsafe { NSAccessibilityStaticTextRole };
        assert_eq!(text.accessibilityRole().as_deref(), Some(role));
        let row = table.rowViewAtRow_makeIfNecessary(1, false);
        assert!(!cell.accessibilityPerformPress());
        assert!(!row.expect("a row").accessibilityPerformPress());
        driver.press_table_row(id, 1).unwrap();
        assert_eq!(ACTIVATED.take(), [[1]], "{columns}");
        let selection = driver.table_selection(id).unwrap();
        assert_eq!((selection.ranges.len(), selection.lead), (1, Some(1)));
        assert_eq!(place(&driver, &window), "list");
    }
}

/// The press goes as the table offers it no more, or is disabled, or its row
/// is, and comes back.
fn a_native_press_is_offered_while_it_does_something() {
    use aluminium_core::protocol::{Mutation, Prop};
    let off = signal(2);
    let mut driver = boot(move || native_rows(false, off));
    let id = only(&driver, WidgetKind::Table);
    let offers = |driver: &MacosTestDriver| {
        [1, 2].map(|row| !driver.table_presses(id, row).unwrap().is_empty())
    };
    assert_eq!(offers(&driver), [true, false]);
    off.set(1);
    let batch = driver.core().flush();
    driver.apply(batch);
    driver.pump(SETTLE);
    assert_eq!(offers(&driver), [false, true]);
    for (prop, offered) in [
        (Prop::AccessibilityActions(Actions::NONE), false),
        (Prop::AccessibilityActions(Actions::PRESS), true),
        (Prop::Enabled(false), false),
        (Prop::Enabled(true), true),
    ] {
        let what = format!("{prop:?}");
        driver.apply(vec![Mutation::SetProp { id, prop }]);
        assert_eq!(offers(&driver), [false, offered], "{what}");
    }
}

/// Under an in-window dialog, or an alert of the platform, a row is not
/// pressed, and it is again once that has gone.
fn a_native_press_under_a_dialog_is_refused() {
    for alert in [false, true] {
        let mut driver = boot(move || {
            let cover = Button::new("Cover").on_click(move || {
                if alert {
                    return show_alert(AlertOptions::new("Sure?"), |_| ());
                }
                let over = || Text::new("Over").into();
                SHOWN.set(Some(show_modal_overlay(OverlayPlacement::Center, over)));
            });
            let rows = native_rows(true, signal(2));
            Column::new().child(cover).child(rows).into()
        });
        let id = only(&driver, WidgetKind::Table);
        if alert {
            driver.hold_next_alert();
        }
        driver.perform(only(&driver, WidgetKind::Button), NativeAction::Click);
        driver.pump(SETTLE);
        driver.press_table_row(id, 1).unwrap_err();
        assert_eq!(ACTIVATED.take(), [[0; 0]; 0], "{alert}");
        if alert {
            let window = driver.window(WindowId(1)).expect("the window");
            let sheet = window.attachedSheet().expect("the alert is up");
            window.endSheet(&sheet);
        } else {
            SHOWN.take().expect("it is shown").close();
            let batch = driver.core().flush();
            driver.apply(batch);
        }
        driver.run_for(Duration::from_millis(500));
        driver.press_table_row(id, 1).unwrap();
        assert_eq!(ACTIVATED.take(), [[1]], "{alert}");
    }
}

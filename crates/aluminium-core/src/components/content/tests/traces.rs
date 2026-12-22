//! Appendix A's table traces (`WAVE6.md`) with the real rows core: a
//! `Table` over an app's items on the headless reference, where W6-A2's
//! `tests/wave6_tables.rs` drives the same traces with a scripted
//! stand-in. Each test names its trace and checks what the trace says the
//! user sees: the rows held, the frame, the selection and activation.

use super::table::{the_table, vms, Vm};
use super::{macos, run};
use crate::components::content::{Cell, Table, TableColumn};
use crate::headless::HeadlessUi;
use crate::protocol::{ActivationTargets, Event, RowId, RowRange, RowRef, WidgetId};
use crate::reactive::{signal, Signal};
use crate::view::{Dyn, Text, TextInput};
use std::cell::RefCell;
use std::rc::Rc;

/// A one-column table of `items`, with multiple selection and the
/// activated keys logged.
fn table(
    items: Signal<Vec<Vm>>,
    selection: Signal<Vec<u32>>,
    activated: Rc<RefCell<Vec<Vec<u32>>>>,
) -> Table<Vm, u32> {
    Table::new(move || items.get(), |vm: &Vm| vm.id)
        .column(TableColumn::new("name", "Name", |vm: &Vm| {
            Cell::text(vm.name.clone())
        }))
        .multi_selection(selection)
        .on_activate(move |keys| activated.borrow_mut().push(keys))
}

type Log = Rc<RefCell<Vec<Vec<u32>>>>;
type Mounted = (HeadlessUi, WidgetId, Signal<Vec<Vm>>, Signal<Vec<u32>>, Log);

fn mount(n: u32) -> Mounted {
    let items = signal(vms(n));
    let selection = signal(Vec::new());
    let activated = Rc::new(RefCell::new(Vec::new()));
    let a = activated.clone();
    let ui = run(macos(), 400.0, 300.0, move || {
        table(items, selection, a.clone()).into()
    });
    let id = the_table(&ui);
    (ui, id, items, selection, activated)
}

fn held(ui: &HeadlessUi, id: WidgetId) -> Vec<u32> {
    ui.table(id).rows().map(|r| r.index).collect()
}

fn last_frame(ui: &mut HeadlessUi, id: WidgetId) -> crate::inspect::PresentedFrame {
    ui.take_presented(id).pop().expect("a frame")
}

/// A1: the first mount puts the visible rows and half a viewport more in
/// one round, and the first frame has every visible row's content.
#[test]
fn a1_first_mount_puts_the_view_and_its_overscan_in_one_round() {
    let (mut ui, id, ..) = mount(1_000);
    let visible = ui.table(id).visible().expect("rows in view");
    assert_eq!(visible.first, 0);
    let overscan = visible.count / 2;
    assert_eq!(
        held(&ui, id),
        (0..visible.count + overscan).collect::<Vec<_>>()
    );
    let frame = last_frame(&mut ui, id);
    assert_eq!(frame.rows.len() as u32, visible.count);
    for (i, row) in frame.rows.iter().enumerate() {
        assert_eq!(row.index, i as u32);
        assert!(row.id.is_some(), "row {i} drawn with content");
        assert_eq!(row.title, format!("vm {i}"));
    }
}

/// A2: a fling to row 400 puts 400 and the overscan around it, releases
/// everything before, and the frame shows row 400 at the top; a taller row
/// in view keeps row 400 there.
#[test]
fn a2_a_fling_puts_the_new_view_and_releases_the_old_one() {
    let items = signal(vms(1_000));
    let mut ui = run(macos(), 400.0, 300.0, move || {
        Table::new(move || items.get(), |vm: &Vm| vm.id)
            .column(TableColumn::new("name", "Name", |vm: &Vm| match vm.id {
                403 => Cell::text("vm 403\nmuch taller").lines(3),
                _ => Cell::text(vm.name.clone()),
            }))
            .into()
    });
    let id = the_table(&ui);
    let estimate = ui.table(id).height_of(0);
    ui.take_presented(id);
    ui.scroll_table_to(id, 400);
    let t = ui.table(id);
    let visible = t.visible().unwrap();
    assert_eq!(visible.first, 400);
    let rows = held(&ui, id);
    assert!(
        rows.iter().all(|i| *i >= 390),
        "the old rows went: {rows:?}"
    );
    assert!((400..400 + visible.count).all(|i| rows.contains(&i)));
    assert!(ui.table(id).height_of(403) > estimate, "row 403 is taller");
    let frame = last_frame(&mut ui, id);
    assert_eq!(frame.rows[0].index, 400, "row 400 stays at the top");
    assert!(frame.rows[0].y.abs() < 0.5);
    assert!(frame.rows.iter().all(|r| r.id.is_some()), "no placeholder");
    assert!(ui.last_row_step().rounds <= crate::headless::ROW_STEP_ROUNDS);
}

/// A3: building a row closes the table (its handler hides it). The reply
/// destroys the table, and nothing of it is touched again.
#[test]
fn a3_a_reply_that_destroys_the_table_leaves_nothing_behind() {
    let items = signal(vms(1_000));
    let shown = signal(true);
    let mut ui = run(macos(), 400.0, 300.0, move || {
        Dyn::new(move || match shown.get() {
            true => Table::new(move || items.get(), |vm: &Vm| vm.id)
                .column(TableColumn::new("name", "Name", move |vm: &Vm| {
                    if vm.id == 400 {
                        shown.set(false);
                    }
                    Cell::text(vm.name.clone())
                }))
                .into(),
            false => Text::new("closed").into(),
        })
        .into()
    });
    let id = the_table(&ui);
    ui.scroll_table_to(id, 400);
    ui.flush();
    assert!(!ui.has_table(id), "the table is gone");
    assert!(ui.find_by_text("closed").is_some());
    assert!(ui.take_presented(id).is_empty(), "no frame of it");
}

/// A4: a splice inside the shown range puts the new rows in the same
/// batch, and the frame shows them, never the old ones or a placeholder.
#[test]
fn a4_a_splice_inside_the_view_shows_the_new_rows_at_once() {
    let (mut ui, id, items, ..) = mount(100);
    ui.scroll_table_to(id, 10);
    ui.take_presented(id);
    let before = ui.table(id).revision;
    items.update(|v| {
        v[12] = Vm {
            id: 1012,
            name: "new 12".into(),
            cpu: 0,
        };
        v[13] = Vm {
            id: 1013,
            name: "new 13".into(),
            cpu: 0,
        };
    });
    ui.flush();
    assert!(ui.table(id).revision > before);
    let frame = last_frame(&mut ui, id);
    let title = |i: u32| {
        frame
            .rows
            .iter()
            .find(|r| r.index == i)
            .unwrap()
            .title
            .clone()
    };
    assert_eq!(title(12), "new 12");
    assert_eq!(title(13), "new 13");
    assert!(frame.rows.iter().all(|r| r.id.is_some()), "no placeholder");
}

/// The events of a double-click on row `index` as the user saw it, at
/// `revision`, delivered late.
fn late_click(ui: &mut HeadlessUi, id: WidgetId, revision: u64, index: u32, row: RowId) {
    let lead = RowRef::new(index, Some(row));
    ui.deliver(Event::RowSelectionChanged {
        id,
        revision,
        ranges: vec![RowRange {
            first: index,
            count: 1,
        }],
        lead: Some(lead),
    });
    ui.deliver(Event::RowsActivated {
        id,
        revision,
        targets: ActivationTargets::Row(lead),
    });
}

fn letters(names: &[&str]) -> Vec<Vm> {
    names
        .iter()
        .enumerate()
        .map(|(i, n)| Vm {
            id: (n.as_bytes()[0] - b'A') as u32,
            name: n.to_string(),
            cpu: i as u32,
        })
        .collect()
}

const A_TO_J: [&str; 10] = ["A", "B", "C", "D", "E", "F", "G", "H", "I", "J"];
const H: u32 = 7;

fn mount_letters() -> (Mounted, u64, RowId) {
    let items = signal(letters(&A_TO_J));
    let selection = signal(Vec::new());
    let activated = Rc::new(RefCell::new(Vec::new()));
    let a = activated.clone();
    let ui = run(macos(), 400.0, 400.0, move || {
        table(items, selection, a.clone()).into()
    });
    let id = the_table(&ui);
    let t = ui.table(id);
    let (revision, row) = (t.revision, t.row(H).unwrap().id);
    ((ui, id, items, selection, activated), revision, row)
}

/// A5: a double-click on H that the core handles after an insertion, a
/// move and a sort selects and activates H, wherever it went.
#[test]
fn a5_late_events_find_their_row_through_edits_and_a_sort() {
    let ((mut ui, id, items, selection, activated), revision, r8) = mount_letters();
    // X at 0, H to 2, then a sort by name descending: a reset.
    items.update(|v| v.insert(0, letters(&["X"])[0].clone()));
    ui.flush();
    items.update(|v| {
        let h = v.remove(8);
        v.insert(2, h);
    });
    ui.flush();
    items.update(|v| v.sort_by(|a, b| b.name.cmp(&a.name)));
    ui.flush();
    late_click(&mut ui, id, revision, H, r8);
    assert_eq!(selection.get(), vec![H], "H is selected where it is now");
    assert_eq!(
        *activated.borrow(),
        vec![vec![H]],
        "H, and only H, is activated"
    );
    let at = ui.table(id).selection.clone();
    let h_at = ui.table(id).index_of(r8).unwrap();
    assert_eq!(
        at,
        vec![RowRange {
            first: h_at,
            count: 1
        }]
    );
}

#[test]
fn a5_only_the_insertion() {
    let ((mut ui, id, items, selection, activated), revision, r8) = mount_letters();
    items.update(|v| v.insert(0, letters(&["X"])[0].clone()));
    ui.flush();
    late_click(&mut ui, id, revision, H, r8);
    assert_eq!(selection.get(), vec![H]);
    assert_eq!(*activated.borrow(), vec![vec![H]]);
    assert_eq!(ui.table(id).index_of(r8), Some(8));
}

#[test]
fn a5_the_row_was_removed() {
    let ((mut ui, id, items, selection, activated), revision, r8) = mount_letters();
    items.update(|v| {
        v.remove(H as usize);
    });
    ui.flush();
    late_click(&mut ui, id, revision, H, r8);
    assert!(activated.borrow().is_empty(), "nothing activated");
    assert!(selection.get().is_empty(), "the selection was rejected");
    assert!(ui.table(id).selection.is_empty(), "and answered");
}

#[test]
fn a5_nine_insertions_then_a_click_and_a_wider_selection() {
    let ((mut ui, id, items, selection, activated), revision, r8) = mount_letters();
    for n in 0..9 {
        items.update(|v| {
            v.insert(
                0,
                Vm {
                    id: 100 + n,
                    name: format!("new {n}"),
                    cpu: 0,
                },
            )
        });
        ui.flush();
    }
    late_click(&mut ui, id, revision, H, r8);
    assert_eq!(selection.get(), vec![H]);
    assert_eq!(*activated.borrow(), vec![vec![H]]);
    // Three rows as of revision 4 cannot be mapped: answered as it is.
    ui.deliver(Event::RowSelectionChanged {
        id,
        revision,
        ranges: vec![RowRange { first: 2, count: 3 }],
        lead: Some(RowRef::new(2, None)),
    });
    assert_eq!(selection.get(), vec![H]);
    let h_at = ui.table(id).index_of(r8).unwrap();
    assert_eq!(
        ui.table(id).selection,
        vec![RowRange {
            first: h_at,
            count: 1
        }]
    );
}

#[test]
fn a5_return_then_a_new_selection_activates_what_return_was_on() {
    let ((mut ui, id, _items, selection, activated), revision, r8) = mount_letters();
    selection.set(vec![H]);
    ui.flush();
    // The app selects J before the Return is handled: no revision moves.
    selection.set(vec![9]);
    ui.flush();
    assert_eq!(ui.table(id).revision, revision);
    ui.deliver(Event::RowsActivated {
        id,
        revision,
        targets: ActivationTargets::Row(RowRef::new(H, Some(r8))),
    });
    assert_eq!(*activated.borrow(), vec![vec![H]]);
    assert_eq!(selection.get(), vec![9], "J stays selected");
}

#[test]
fn a5_return_on_several_rows_maps_them_through_an_insertion_but_not_a_sort() {
    for sort in [false, true] {
        let ((mut ui, id, items, _selection, activated), revision, _) = mount_letters();
        items.update(|v| {
            v.insert(
                3,
                Vm {
                    id: 24,
                    name: "Y".into(),
                    cpu: 0,
                },
            )
        });
        ui.flush();
        if sort {
            items.update(|v| v.sort_by(|a, b| b.name.cmp(&a.name)));
            ui.flush();
        }
        ui.deliver(Event::RowsActivated {
            id,
            revision,
            targets: ActivationTargets::Ranges(vec![RowRange { first: 2, count: 2 }]),
        });
        match sort {
            false => assert_eq!(*activated.borrow(), vec![vec![2, 3]], "C and D, not Y"),
            true => assert!(activated.borrow().is_empty(), "not through a reset"),
        }
    }
}

/// A6: a focused editor with marked text in row 3 survives a scroll to
/// row 500, a sort that moves its row and keeps its cell, and goes with
/// its row, leaving the focus on the table.
#[test]
fn a6_a_focused_editor_stays_through_a_scroll_and_a_sort_and_goes_with_its_row() {
    let items = signal(vms(1_000));
    let mut ui = run(macos(), 400.0, 300.0, move || {
        Table::new(move || items.get(), |vm: &Vm| vm.id)
            .column(TableColumn::new("name", "Name", |vm: &Vm| {
                Cell::text(vm.name.clone())
            }))
            .column(TableColumn::new("note", "Note", |vm: &Vm| {
                let id = vm.id;
                Cell::view(move || TextInput::new().bind(signal(format!("note {id}"))))
            }))
            .into()
    });
    let id = the_table(&ui);
    let field = ui.find_by_text("note 3").expect("row 3's field");
    let r4 = ui.table(id).row(3).unwrap().id;
    ui.focus(field);
    ui.compose_text(field, "note 3ü");
    ui.scroll_table_to(id, 500);
    assert_eq!(ui.table(id).visible().unwrap().first, 500);
    assert_eq!(ui.focused(), Some(field), "the field keeps the focus");
    assert!(ui.table(id).index_of(r4).is_some(), "its row is pinned");
    assert!(ui.widget(field).composing && ui.widget(field).text == "note 3ü");
    let (_, inside) = ui.host_placement(field).unwrap();
    assert!(!inside, "its host is outside the clip");
    // A sort moves the row to 40: the same field, focus and marked text.
    items.update(|v| {
        let row = v.remove(3);
        v.insert(40, row);
    });
    ui.flush();
    assert_eq!(ui.table(id).index_of(r4), Some(40));
    assert_eq!(ui.focused(), Some(field));
    assert!(ui.widget(field).composing && ui.widget(field).text == "note 3ü");
    ui.scroll_table_to(id, 38);
    let (_, inside) = ui.host_placement(field).unwrap();
    assert!(inside, "in row 40's place");
    // The row goes: the field with it, and the table has the focus.
    items.update(|v| {
        v.remove(40);
    });
    ui.flush();
    assert!(!ui.widgets.contains_key(&field));
    assert_eq!(ui.focused(), Some(id));
}

/// A7: rows inserted above keep the anchor row where it is; with
/// `KeepTop`, a filter that removes the anchor keeps its nearest surviving
/// successor at its place.
#[test]
fn a7_the_anchor_holds_through_insertions_and_a_filter() {
    let items = signal(vms(200));
    let mut ui = run(macos(), 400.0, 300.0, move || {
        Table::new(move || items.get(), |vm: &Vm| vm.id)
            .column(TableColumn::new("name", "Name", |vm: &Vm| match vm.id {
                20 => Cell::text("vm 20\ntall\ntaller").lines(3),
                _ => Cell::text(vm.name.clone()),
            }))
            .selection(signal(None))
            .into()
    });
    let id = the_table(&ui);
    // The top edge cuts row 20, 10pt below its top.
    let top = ui.table(id).top_of(20) + 10.0;
    ui.scroll_table_to_offset(id, top);
    let place = |ui: &HeadlessUi, index: u32| {
        let t = ui.table(id);
        t.top_of(index) - t.offset()
    };
    assert!((place(&ui, 20) + 10.0).abs() < 0.5);
    // Three rows at 5: row 20 is 23, still 10pt above the top edge.
    items.update(|v| {
        for n in 0..3 {
            v.insert(
                5,
                Vm {
                    id: 900 + n,
                    name: format!("new {n}"),
                    cpu: 0,
                },
            );
        }
    });
    ui.flush();
    assert!((place(&ui, 23) + 10.0).abs() < 0.5, "{}", place(&ui, 23));
    // A filter removes the anchor row and others: the next survivor keeps
    // its place.
    let next = place(&ui, 24);
    items.update(|v| v.retain(|vm| vm.id != 20 && vm.id % 7 != 3));
    ui.flush();
    let survivor = ui
        .table(id)
        .rows()
        .find(|r| r.cells[0].text == "vm 21")
        .map(|r| r.index)
        .expect("vm 21 is held");
    assert!(
        (place(&ui, survivor) - next).abs() < 0.5,
        "{} vs {next}",
        place(&ui, survivor)
    );
}

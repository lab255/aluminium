//! Appendix A's table traces and the sentences of `WAVE6.md` §2.1 that no
//! trace covers, against the headless reference (W6-A2), driven by a
//! scripted stand-in for the rows core: a [`WidgetOwner`] that holds the
//! keys, answers the row step's requests and resolves late events with
//! the core's [`EditLog`].

use aluminium_core::headless::{HeadlessUi, ROW_STEP_ROUNDS};
use aluminium_core::inspect::PresentedFrame;
use aluminium_core::protocol::*;
use aluminium_core::rows::{map_ranges, ActivationOutcome, EditLog, SelectionOutcome};
use aluminium_core::runtime::WidgetOwner;
use aluminium_core::{App, Column, Window};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;

// ---------------------------------------------------------------------------
// The stand-in rows core

#[derive(Clone, Debug)]
struct Key {
    id: RowId,
    title: String,
    height: f32,
}

type Hook = Box<dyn FnMut(&mut Model, &Event) -> Option<Vec<Mutation>>>;

/// What the stand-in core knows: the keys in order, its edit log, what
/// the backend holds, the selection and what was activated.
struct Model {
    table: WidgetId,
    columns: usize,
    keys: Vec<Key>,
    log: EditLog,
    next_id: u64,
    /// Rows put before and after the visible range.
    overscan: u32,
    held: BTreeSet<RowId>,
    pinned: BTreeSet<RowId>,
    selection: Vec<RowRange>,
    lead: Option<u32>,
    /// Each activation's rows, by title.
    activated: Vec<Vec<String>>,
    received: Vec<Event>,
    /// Answers an event instead of the default, when it returns `Some`.
    hook: Option<Hook>,
}

impl Model {
    fn new(table: WidgetId, columns: usize, overscan: u32) -> Self {
        Self {
            table,
            columns,
            keys: Vec::new(),
            log: EditLog::new(),
            next_id: 0,
            overscan,
            held: BTreeSet::new(),
            pinned: BTreeSet::new(),
            selection: Vec::new(),
            lead: None,
            activated: Vec::new(),
            received: Vec::new(),
            hook: None,
        }
    }

    fn revision(&self) -> u64 {
        self.log.revision()
    }

    fn key(&mut self, title: &str) -> Key {
        self.next_id += 1;
        Key {
            id: RowId(self.next_id),
            title: title.into(),
            height: 24.0,
        }
    }

    fn live(&self, id: RowId) -> Option<u32> {
        self.keys.iter().position(|k| k.id == id).map(|i| i as u32)
    }

    fn id_at(&self, index: u32) -> RowId {
        self.keys[index as usize].id
    }

    fn row(&self, index: u32) -> TableRow {
        let k = &self.keys[index as usize];
        let cells = (0..self.columns)
            .map(|c| {
                TableCell::text(if c == 0 {
                    k.title.clone()
                } else {
                    format!("{} {c}", k.title)
                })
            })
            .collect();
        TableRow::new(k.id, index, k.height, cells)
    }

    fn put(&mut self, indices: impl IntoIterator<Item = u32>) -> Mutation {
        let rows: Vec<TableRow> = indices.into_iter().map(|i| self.row(i)).collect();
        for r in &rows {
            self.held.insert(r.id);
        }
        Mutation::PutRows {
            id: self.table,
            rows,
        }
    }

    fn edit(&mut self, edit: RowEdit, anchor: AnchorRule) -> Mutation {
        let revision = self.log.record(edit.clone());
        let keys = &self.keys;
        self.held.retain(|id| keys.iter().any(|k| k.id == *id));
        self.pinned.retain(|id| keys.iter().any(|k| k.id == *id));
        match &edit {
            RowEdit::Reset { .. } => {
                self.selection.clear();
                self.lead = None;
            }
            _ => self.selection = map_ranges(&edit, &self.selection).unwrap_or_default(),
        }
        Mutation::EditRows {
            id: self.table,
            revision,
            edit,
            anchor,
        }
    }

    fn insert_keys(&mut self, at: u32, keys: Vec<Key>) -> Mutation {
        let n = keys.len() as u32;
        let at_usize = at as usize;
        self.keys.splice(at_usize..at_usize, keys);
        self.edit(
            RowEdit::Splice {
                at,
                removed: 0,
                inserted: n,
            },
            AnchorRule::KeepTop,
        )
    }

    fn insert(&mut self, at: u32, titles: &[&str]) -> Mutation {
        let keys = titles.iter().map(|t| self.key(t)).collect();
        self.insert_keys(at, keys)
    }

    fn insert_n(&mut self, at: u32, n: u32) -> Mutation {
        let keys = (0..n).map(|i| self.key(&format!("row {i}"))).collect();
        self.insert_keys(at, keys)
    }

    fn remove(&mut self, at: u32, n: u32) -> Mutation {
        self.keys.drain(at as usize..(at + n) as usize);
        self.edit(
            RowEdit::Splice {
                at,
                removed: n,
                inserted: 0,
            },
            AnchorRule::KeepTop,
        )
    }

    fn replace(&mut self, at: u32, titles: &[&str]) -> Mutation {
        let keys: Vec<Key> = titles.iter().map(|t| self.key(t)).collect();
        let n = keys.len() as u32;
        self.keys.splice(at as usize..(at + n) as usize, keys);
        self.edit(
            RowEdit::Splice {
                at,
                removed: n,
                inserted: n,
            },
            AnchorRule::KeepTop,
        )
    }

    fn move_rows(&mut self, from: u32, count: u32, to: u32) -> Mutation {
        let moved: Vec<Key> = self
            .keys
            .drain(from as usize..(from + count) as usize)
            .collect();
        self.keys.splice(to as usize..to as usize, moved);
        self.edit(RowEdit::Move { from, count, to }, AnchorRule::KeepTop)
    }

    /// A sort or a filter: the keys in `order` (a key left out is
    /// removed), each held row that stays named with its new index.
    fn reset(&mut self, order: Vec<RowId>, anchor: AnchorRule) -> Mutation {
        let keys: Vec<Key> = order
            .iter()
            .map(|id| {
                self.keys
                    .iter()
                    .find(|k| k.id == *id)
                    .expect("a key")
                    .clone()
            })
            .collect();
        let held: Vec<(RowId, u32)> = keys
            .iter()
            .enumerate()
            .filter(|(_, k)| self.held.contains(&k.id))
            .map(|(i, k)| (k.id, i as u32))
            .collect();
        self.keys = keys;
        self.edit(
            RowEdit::Reset {
                count: self.keys.len() as u32,
                held,
            },
            anchor,
        )
    }

    /// The default answers.
    fn answer(&mut self, event: &Event) -> Vec<Mutation> {
        let current = self.revision();
        match event {
            Event::RowsVisible { revision, rows, .. } => {
                if *revision != current {
                    return Vec::new();
                }
                let count = self.keys.len() as u32;
                let first = rows.first.saturating_sub(self.overscan);
                let end = (rows.first + rows.count + self.overscan).min(count);
                let missing: Vec<u32> = (first..end)
                    .filter(|i| !self.held.contains(&self.id_at(*i)))
                    .collect();
                let excess: Vec<RowId> = self
                    .held
                    .iter()
                    .copied()
                    .filter(|id| {
                        !self.pinned.contains(id)
                            && self.live(*id).is_none_or(|i| i < first || i >= end)
                    })
                    .collect();
                let mut out = Vec::new();
                if !missing.is_empty() {
                    out.push(self.put(missing));
                }
                if !excess.is_empty() {
                    for id in &excess {
                        self.held.remove(id);
                    }
                    out.push(Mutation::ReleaseRows {
                        id: self.table,
                        rows: excess,
                    });
                }
                out
            }
            Event::RowWanted {
                revision, index, ..
            } => {
                if *revision != current
                    || *index as usize >= self.keys.len()
                    || self.held.contains(&self.id_at(*index))
                {
                    return Vec::new();
                }
                vec![self.put([*index])]
            }
            Event::LocateRow { request, query, .. } => {
                let row = match query {
                    RowQuery::Id(id) => self.live(*id).map(|i| RowRef::new(i, Some(*id))),
                    RowQuery::Name { text, after } | RowQuery::Identifier { text, after } => {
                        let start = after
                            .and_then(|a| self.live(a))
                            .map_or(0, |i| i as usize + 1);
                        self.keys
                            .iter()
                            .enumerate()
                            .skip(start)
                            .find(|(_, k)| k.title == *text)
                            .map(|(i, k)| RowRef::new(i as u32, Some(k.id)))
                    }
                    _ => None,
                };
                vec![Mutation::RowLocated {
                    id: self.table,
                    request: *request,
                    revision: current,
                    row,
                }]
            }
            Event::RowSelectionChanged {
                revision,
                ranges,
                lead,
                ..
            } => {
                let outcome = self
                    .log
                    .resolve_selection(*revision, ranges, *lead, |id| self.live(id));
                match outcome {
                    SelectionOutcome::Mapped {
                        ranges: mapped,
                        lead,
                    } => {
                        let differs = *revision != current || mapped != *ranges;
                        self.selection = mapped.clone();
                        self.lead = lead;
                        if differs {
                            vec![Mutation::SelectRows {
                                id: self.table,
                                ranges: mapped,
                                lead,
                            }]
                        } else {
                            Vec::new()
                        }
                    }
                    _ => vec![Mutation::SelectRows {
                        id: self.table,
                        ranges: self.selection.clone(),
                        lead: self.lead,
                    }],
                }
            }
            Event::RowsActivated {
                revision, targets, ..
            } => {
                if let ActivationOutcome::Rows(ranges) =
                    self.log
                        .resolve_activation(*revision, targets, |id| self.live(id))
                {
                    let titles = ranges
                        .iter()
                        .flat_map(|r| r.first..r.first + r.count)
                        .map(|i| self.keys[i as usize].title.clone())
                        .collect();
                    self.activated.push(titles);
                }
                Vec::new()
            }
            Event::RowHeld { row, held, .. } => {
                if *held {
                    self.pinned.insert(*row);
                } else {
                    self.pinned.remove(row);
                }
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn visible_requests(&self) -> Vec<(u64, RowRange)> {
        self.received
            .iter()
            .filter_map(|e| match e {
                Event::RowsVisible { revision, rows, .. } => Some((*revision, *rows)),
                _ => None,
            })
            .collect()
    }
}

struct StandIn(Rc<RefCell<Model>>);

impl WidgetOwner for StandIn {
    fn event(&self, event: Event) -> Vec<Mutation> {
        let mut m = self.0.borrow_mut();
        m.received.push(event.clone());
        if let Some(mut hook) = m.hook.take() {
            let answer = hook(&mut m, &event);
            if m.hook.is_none() {
                m.hook = Some(hook);
            }
            if let Some(answer) = answer {
                return answer;
            }
        }
        m.answer(&event)
    }
}

const WINDOW: WindowId = WindowId(1);

fn range(first: u32, count: u32) -> RowRange {
    RowRange::new(first, count).unwrap()
}

fn table_model(columns: usize) -> TableModel {
    let columns = (0..columns)
        .map(|c| TableColumnSpec::new(ColumnId(c as u32 + 1), format!("C{c}"), 100.0))
        .collect();
    let mut model = TableModel::new(columns, 24.0);
    model.selection = TableSelection::Multiple;
    model
}

struct Fixture {
    ui: HeadlessUi,
    model: Rc<RefCell<Model>>,
    table: WidgetId,
}

impl Fixture {
    /// A window with an empty column, and a table the stand-in owns.
    fn empty(columns: usize, overscan: u32) -> Self {
        let ui = HeadlessUi::new(App::new().window(Window::new("t", || Column::new().into())));
        let table = ui.core().reserve_widget_id();
        let model = Rc::new(RefCell::new(Model::new(table, columns, overscan)));
        ui.core()
            .set_widget_owner(table, Some(Rc::new(StandIn(model.clone()))));
        Self { ui, model, table }
    }

    /// The first-mount batch: `Create` with the model, the first
    /// `EditRows`, `SetFrame`.
    fn mount(&mut self, first: Mutation, viewport: f32) {
        let columns = self.model.borrow().columns;
        self.ui.apply_mutations(vec![
            Mutation::Create {
                id: self.table,
                kind: WidgetKind::Table,
                parent: NativeParent::Window(WINDOW),
                props: vec![Prop::TableModel(Box::new(table_model(columns)))],
                before: None,
            },
            first,
            Mutation::SetFrame {
                id: self.table,
                frame: Rect::new(0.0, 0.0, 300.0, viewport),
            },
        ]);
    }

    /// A table of `rows` rows titled `row N`, `viewport` points tall.
    fn new(rows: u32, viewport: f32, overscan: u32) -> Self {
        let mut f = Self::empty(1, overscan);
        let first = f.model.borrow_mut().insert_n(0, rows);
        f.mount(first, viewport);
        f
    }

    fn apply(&mut self, batch: Vec<Mutation>) {
        self.ui.apply_mutations(batch);
    }

    fn frames(&mut self) -> Vec<PresentedFrame> {
        self.ui.take_presented(self.table)
    }

    fn last_frame(&mut self) -> PresentedFrame {
        self.frames().pop().expect("a frame")
    }

    fn held(&self) -> Vec<u32> {
        self.ui.table(self.table).rows().map(|r| r.index).collect()
    }

    fn clear_received(&self) {
        self.model.borrow_mut().received.clear();
    }

    fn visible_requests(&self) -> Vec<(u64, RowRange)> {
        self.model.borrow().visible_requests()
    }
}

/// The panic message of `f`, which must panic.
fn refusal(f: impl FnOnce()) -> String {
    let err = catch_unwind(AssertUnwindSafe(f)).expect_err("refused");
    err.downcast_ref::<String>()
        .cloned()
        .or_else(|| err.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// A1. First mount

#[test]
fn a1_first_mount() {
    let mut f = Fixture::new(1000, 240.0, 5);
    // After layout and before the first frame: one request.
    assert_eq!(f.visible_requests(), [(1, range(0, 10))]);
    assert_eq!(f.held(), (0..15).collect::<Vec<_>>());
    // Revision and range unchanged: it stopped after one round.
    assert_eq!(f.ui.last_row_step().rounds, 1);
    assert_eq!(f.ui.last_row_step().requests, 1);
    assert!(!f.ui.last_row_step().left_over);
    // Frame 1: rows 0 to 9 with content, and no placeholder.
    let frames = f.frames();
    assert_eq!(frames.len(), 1, "{frames:?}");
    let rows = &frames[0].rows;
    assert_eq!(rows.len(), 10);
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(row.index, i as u32);
        assert!(row.id.is_some(), "placeholder at {i}");
        assert_eq!(row.title, format!("row {i}"));
        assert_eq!(row.y, 24.0 * i as f64);
        assert_eq!(row.height, 24.0);
    }
}

// ---------------------------------------------------------------------------
// A2. A fling

#[test]
fn a2_a_fling() {
    let mut f = Fixture::new(1000, 240.0, 5);
    f.frames();
    f.clear_received();
    // Row 403 is 54pt, which the backend learns from the reply.
    f.model.borrow_mut().keys[403].height = 54.0;
    f.ui.scroll_table_to(f.table, 400);
    // Round 1 asks for 400+10 and gets 395..414, releasing 0..14; row 403
    // pushes 409 out of view, so round 2 asks for 400+9.
    assert_eq!(
        f.visible_requests(),
        [(1, range(400, 10)), (1, range(400, 9))]
    );
    assert_eq!(f.ui.last_row_step().rounds, 2);
    assert!(!f.held().contains(&0) && !f.held().contains(&14));
    assert!(f.held().contains(&395) && f.held().contains(&413));
    let frame = f.last_frame();
    let indexes: Vec<u32> = frame.rows.iter().map(|r| r.index).collect();
    assert_eq!(indexes, (400..409).collect::<Vec<_>>());
    assert!(frame.rows.iter().all(|r| r.id.is_some()));
    // Row 400 is still at the top; 408 starts at 222.
    assert_eq!(frame.rows[0].y, 0.0);
    assert_eq!(frame.rows[3].height, 54.0);
    assert_eq!(frame.rows[8].y, 222.0);
}

// ---------------------------------------------------------------------------
// A3. The reply destroys the table

#[test]
fn a3_the_reply_destroys_the_table() {
    let mut f = Fixture::empty(1, 5);
    // A second table, after the first in the dispatcher's order.
    let other = f.ui.core().reserve_widget_id();
    let other_model = Rc::new(RefCell::new(Model::new(other, 1, 5)));
    f.ui.core()
        .set_widget_owner(other, Some(Rc::new(StandIn(other_model.clone()))));
    let table = f.table;
    // While handling `RowsVisible` the core drains a posted closure that
    // closes the panel: the reply is `PutRows`, then `Destroy`.
    f.model.borrow_mut().hook = Some(Box::new(move |m, e| match e {
        Event::RowsVisible { .. } => {
            let mut out = m.answer(e);
            out.push(Mutation::Destroy { id: table });
            Some(out)
        }
        _ => None,
    }));
    let first = f.model.borrow_mut().insert_n(0, 100);
    let second = other_model.borrow_mut().insert_n(0, 100);
    f.apply(vec![
        Mutation::Create {
            id: table,
            kind: WidgetKind::Table,
            parent: NativeParent::Window(WINDOW),
            props: vec![Prop::TableModel(Box::new(table_model(1)))],
            before: None,
        },
        first,
        Mutation::SetFrame {
            id: table,
            frame: Rect::new(0.0, 0.0, 300.0, 240.0),
        },
        Mutation::Create {
            id: other,
            kind: WidgetKind::Table,
            parent: NativeParent::Window(WINDOW),
            props: vec![Prop::TableModel(Box::new(table_model(1)))],
            before: None,
        },
        second,
        Mutation::SetFrame {
            id: other,
            frame: Rect::new(0.0, 240.0, 300.0, 240.0),
        },
    ]);
    // The table is gone, its pending work with it; nothing more was asked
    // for it, and the next frame has no table.
    assert!(!f.ui.has_table(table));
    assert_eq!(f.visible_requests(), [(1, range(0, 10))]);
    assert!(f.ui.take_presented(table).is_empty());
    // The other table went on.
    assert_eq!(other_model.borrow().visible_requests(), [(1, range(0, 10))]);
    let frame = f.ui.take_presented(other).pop().expect("a frame");
    assert!(frame.rows.iter().all(|r| r.id.is_some()));
}

// ---------------------------------------------------------------------------
// A4. A splice inside the same range

/// Rows 10 to 19 shown at revision 2.
fn a4_fixture(overscan: u32) -> Fixture {
    let mut f = Fixture::new(100, 240.0, overscan);
    let edit = f.model.borrow_mut().insert_n(100, 1);
    f.apply(vec![edit]);
    f.ui.scroll_table_to(f.table, 10);
    assert_eq!(f.ui.table(f.table).revision, 2);
    f.frames();
    f.clear_received();
    f
}

#[test]
fn a4_a_splice_inside_the_same_range() {
    let mut f = a4_fixture(5);
    let edit = f.model.borrow_mut().replace(12, &["new 12", "new 13"]);
    let put = f.model.borrow_mut().put([12, 13]);
    f.apply(vec![edit, put]);
    // The range is still 10+10, but the revision is not.
    assert_eq!(f.visible_requests(), [(3, range(10, 10))]);
    let frame = f.last_frame();
    assert_eq!(frame.rows[2].title, "new 12");
    assert_eq!(frame.rows[3].title, "new 13");
    assert!(frame.rows.iter().all(|r| r.id.is_some()));
}

#[test]
fn a4_a_hole_left_by_the_edit_is_filled_by_the_reply() {
    let mut f = a4_fixture(5);
    let edit = f.model.borrow_mut().replace(12, &["new 12", "new 13"]);
    f.apply(vec![edit]);
    assert_eq!(f.visible_requests(), [(3, range(10, 10))]);
    let frame = f.last_frame();
    assert_eq!(frame.rows[2].title, "new 12");
    assert_eq!(frame.rows[3].title, "new 13");
}

#[test]
fn a4_past_the_budget_a_hole_is_a_placeholder_never_the_old_row() {
    let mut f = a4_fixture(5);
    // A core that never fills the hole.
    f.model.borrow_mut().hook = Some(Box::new(|_, e| {
        matches!(e, Event::RowsVisible { .. }).then(Vec::new)
    }));
    let edit = f.model.borrow_mut().replace(12, &["new 12", "new 13"]);
    f.apply(vec![edit]);
    let frame = f.last_frame();
    assert_eq!(frame.rows[2].id, None);
    assert_eq!(frame.rows[2].title, "");
    assert_eq!(frame.rows[3].id, None);
    assert!(f.ui.table(f.table).misses >= 2);
}

// ---------------------------------------------------------------------------
// A5. Late events

/// Rows A to J at 0 to 9, ids r1 to r10, at revision 4.
fn a5_fixture() -> Fixture {
    let mut f = Fixture::empty(1, 5);
    let first = f
        .model
        .borrow_mut()
        .insert(0, &["A", "B", "C", "D", "E", "F", "G", "H", "I", "J"]);
    f.mount(first, 240.0);
    for _ in 0..3 {
        let edit = f.model.borrow_mut().move_rows(0, 1, 0);
        f.apply(vec![edit]);
    }
    assert_eq!(f.ui.table(f.table).revision, 4);
    assert_eq!(f.model.borrow().id_at(7), RowId(8));
    f
}

fn selection_of_h() -> (Event, Event) {
    let h = RowRef::new(7, Some(RowId(8)));
    (
        Event::RowSelectionChanged {
            id: WidgetId(0),
            revision: 4,
            ranges: vec![range(7, 1)],
            lead: Some(h),
        },
        Event::RowsActivated {
            id: WidgetId(0),
            revision: 4,
            targets: ActivationTargets::Row(h),
        },
    )
}

fn retarget(event: Event, table: WidgetId) -> Event {
    match event {
        Event::RowSelectionChanged {
            revision,
            ranges,
            lead,
            ..
        } => Event::RowSelectionChanged {
            id: table,
            revision,
            ranges,
            lead,
        },
        Event::RowsActivated {
            revision, targets, ..
        } => Event::RowsActivated {
            id: table,
            revision,
            targets,
        },
        other => other,
    }
}

#[test]
fn a5_late_events_cross_an_insert_a_move_and_a_sort() {
    let mut f = a5_fixture();
    let (select, activate) = selection_of_h();
    // The app inserts X at 0, moves H to 2, and sorts.
    let insert = f.model.borrow_mut().insert(0, &["X"]);
    let moved = f.model.borrow_mut().move_rows(8, 1, 2);
    f.apply(vec![insert, moved]);
    // The sort puts H at 5.
    let mut order: Vec<RowId> = f.model.borrow().keys.iter().map(|k| k.id).collect();
    order.retain(|id| *id != RowId(8));
    order.insert(5, RowId(8));
    let sort = f.model.borrow_mut().reset(order, AnchorRule::KeepTop);
    f.apply(vec![
        sort,
        Mutation::SelectRows {
            id: f.table,
            ranges: Vec::new(),
            lead: None,
        },
    ]);
    assert_eq!(f.ui.table(f.table).revision, 7);
    f.ui.deliver(retarget(select, f.table));
    f.ui.deliver(retarget(activate, f.table));
    // One row whose lead is live: H is selected at 5, and activated.
    assert_eq!(f.ui.table(f.table).selection, [range(5, 1)]);
    assert_eq!(f.ui.table(f.table).lead, Some(5));
    assert_eq!(f.model.borrow().activated, [vec!["H".to_string()]]);
}

#[test]
fn a5_only_the_insertion() {
    let mut f = a5_fixture();
    let (select, activate) = selection_of_h();
    let insert = f.model.borrow_mut().insert(0, &["X"]);
    f.apply(vec![insert]);
    f.ui.deliver(retarget(select, f.table));
    f.ui.deliver(retarget(activate, f.table));
    assert_eq!(f.ui.table(f.table).selection, [range(8, 1)]);
    assert_eq!(f.model.borrow().activated, [vec!["H".to_string()]]);
}

#[test]
fn a5_h_was_removed() {
    let mut f = a5_fixture();
    let (select, activate) = selection_of_h();
    let remove = f.model.borrow_mut().remove(7, 1);
    f.apply(vec![remove]);
    // The selection is rejected and answered with the core's.
    let n = f.ui.deliver(retarget(select, f.table));
    assert_eq!(n, 1, "answered with SelectRows");
    assert_eq!(f.ui.table(f.table).selection, []);
    f.ui.deliver(retarget(activate, f.table));
    assert!(f.model.borrow().activated.is_empty());
}

#[test]
fn a5_nine_insertions() {
    let mut f = a5_fixture();
    let (select, activate) = selection_of_h();
    for _ in 0..9 {
        let insert = f.model.borrow_mut().insert(0, &["Y"]);
        f.apply(vec![insert]);
    }
    assert_eq!(f.ui.table(f.table).revision, 13);
    // r8 is live: the click on H works as before.
    f.ui.deliver(retarget(select, f.table));
    f.ui.deliver(retarget(activate, f.table));
    assert_eq!(f.ui.table(f.table).selection, [range(16, 1)]);
    assert_eq!(f.model.borrow().activated, [vec!["H".to_string()]]);
    // Three rows at revision 4 cannot be mapped: answered with the core's
    // selection.
    let n = f.ui.deliver(Event::RowSelectionChanged {
        id: f.table,
        revision: 4,
        ranges: vec![range(2, 3)],
        lead: Some(RowRef::new(3, Some(RowId(4)))),
    });
    assert_eq!(n, 1);
    assert_eq!(f.ui.table(f.table).selection, [range(16, 1)]);
    // A row wanted at revision 4 is discarded.
    let n = f.ui.deliver(Event::RowWanted {
        id: f.table,
        revision: 4,
        index: 7,
    });
    assert_eq!(n, 0);
}

#[test]
fn a5_return_then_a_new_selection() {
    let mut f = a5_fixture();
    f.ui.click_row(f.table, 7);
    let activate = Event::RowsActivated {
        id: f.table,
        revision: 4,
        targets: ActivationTargets::Row(RowRef::new(7, Some(RowId(8)))),
    };
    // Before it is handled, the app selects J.
    f.model.borrow_mut().selection = vec![range(9, 1)];
    f.apply(vec![Mutation::SelectRows {
        id: f.table,
        ranges: vec![range(9, 1)],
        lead: Some(9),
    }]);
    f.ui.deliver(activate);
    assert_eq!(f.model.borrow().activated, [vec!["H".to_string()]]);
    assert_eq!(f.ui.table(f.table).selection, [range(9, 1)]);
}

#[test]
fn a5_return_on_several_rows() {
    let mut f = a5_fixture();
    let activate = Event::RowsActivated {
        id: f.table,
        revision: 4,
        targets: ActivationTargets::Ranges(vec![range(2, 2)]),
    };
    let insert = f.model.borrow_mut().insert(3, &["Y"]);
    f.apply(vec![insert]);
    f.ui.deliver(activate);
    assert_eq!(
        f.model.borrow().activated,
        [vec!["C".to_string(), "D".to_string()]]
    );
}

#[test]
fn a5_return_on_several_rows_then_a_sort() {
    let mut f = a5_fixture();
    let activate = Event::RowsActivated {
        id: f.table,
        revision: 4,
        targets: ActivationTargets::Ranges(vec![range(2, 2)]),
    };
    let mut order: Vec<RowId> = f.model.borrow().keys.iter().map(|k| k.id).collect();
    order.reverse();
    let sort = f.model.borrow_mut().reset(order, AnchorRule::KeepTop);
    f.apply(vec![sort]);
    f.ui.deliver(activate);
    assert!(f.model.borrow().activated.is_empty());
}

#[test]
fn a5_return_activates_only_while_the_table_activates() {
    let mut f = a5_fixture();
    f.ui.click_row(f.table, 7);
    assert!(
        !f.ui.press_return_in_table(f.table),
        "TableActivates is false"
    );
    f.apply(vec![Mutation::SetProp {
        id: f.table,
        prop: Prop::TableActivates(true),
    }]);
    assert!(f.ui.press_return_in_table(f.table));
    assert_eq!(f.model.borrow().activated, [vec!["H".to_string()]]);
}

// ---------------------------------------------------------------------------
// A6. A focused editor and a recycled cell

#[test]
fn a6_a_focused_editor_survives_recycling_a_sort_and_ends_with_its_row() {
    let mut f = Fixture::empty(3, 5);
    let first = f.model.borrow_mut().insert_n(0, 1000);
    f.mount(first, 240.0);
    let r4 = f.model.borrow().id_at(3);
    // Row 3 hosts a text field in column 2, focused, with marked text.
    let field = f.ui.core().reserve_widget_id();
    f.ui.core()
        .set_widget_owner(field, Some(Rc::new(StandIn(f.model.clone()))));
    let key = CellKey::new(f.table, r4, ColumnId(2), 1);
    f.apply(vec![
        Mutation::Create {
            id: field,
            kind: WidgetKind::TextInput,
            parent: NativeParent::TableCell(key),
            props: vec![Prop::Text(String::new())],
            before: None,
        },
        Mutation::SetFrame {
            id: field,
            frame: Rect::new(2.0, 2.0, 80.0, 20.0),
        },
        Mutation::Focus { id: field },
    ]);
    f.model.borrow_mut().pinned.insert(r4);
    f.ui.compose_text(field, "か");
    assert_eq!(f.ui.focused(), Some(field));
    assert!(f.ui.widget(field).composing);
    let (frame, inside) = f.ui.host_placement(field).unwrap();
    assert!(inside);
    assert_eq!(frame.y, 3.0 * 24.0 + 2.0);

    // The user scrolls to row 500: everything but r4 is released.
    f.ui.scroll_table_to(f.table, 500);
    assert!(f.held().contains(&3), "r4 is pinned");
    assert!(!f.held().contains(&4));
    let frame = f.last_frame();
    assert_eq!(frame.rows[3].index, 503);
    // The field keeps its focus and marked text; its host is outside the
    // clip, still mapped.
    assert_eq!(f.ui.focused(), Some(field));
    assert!(f.ui.widget(field).composing);
    assert!(!f.ui.is_hidden(field));
    assert!(!f.ui.host_placement(field).unwrap().1);

    // A typed character goes to the same widget.
    f.clear_received();
    f.ui.compose_text(field, "かな");
    assert!(f
        .model
        .borrow()
        .received
        .iter()
        .any(|e| format!("{e:?}").contains(&format!("{field:?}"))));

    // Scrolling back shows the field in place.
    f.ui.scroll_table_to(f.table, 0);
    let (frame, inside) = f.ui.host_placement(field).unwrap();
    assert!(inside);
    assert_eq!(frame.y, 3.0 * 24.0 + 2.0);

    // A sort moves the row to 40: same key, same field, focus and marked
    // text; the host moves with it.
    let mut order: Vec<RowId> = f.model.borrow().keys.iter().map(|k| k.id).collect();
    order.retain(|id| *id != r4);
    order.insert(40, r4);
    let sort = f.model.borrow_mut().reset(order, AnchorRule::KeepTop);
    f.apply(vec![sort]);
    assert_eq!(f.ui.table(f.table).index_of(r4), Some(40));
    assert_eq!(f.ui.focused(), Some(field));
    assert!(f.ui.widget(field).composing);
    let (frame, inside) = f.ui.host_placement(field).unwrap();
    assert!(!inside);
    assert_eq!(
        f64::from(frame.y),
        40.0 * 24.0 + 2.0 - f.ui.table(f.table).offset()
    );

    // The app removes the row: the field is destroyed first, then the
    // row ends; the table has the focus.
    f.clear_received();
    let remove = f.model.borrow_mut().remove(40, 1);
    f.apply(vec![Mutation::Destroy { id: field }, remove]);
    assert_eq!(f.ui.focused(), Some(f.table));
    assert!(f.model.borrow().received.contains(&Event::FocusChanged {
        id: f.table,
        focused: true
    }));
    assert!(!f
        .model
        .borrow()
        .received
        .iter()
        .any(|e| format!("{e:?}").contains(&format!("{field:?}"))));
}

#[test]
fn ending_a_row_that_still_hosts_a_widget_is_a_core_bug() {
    let mut f = Fixture::empty(3, 5);
    let first = f.model.borrow_mut().insert_n(0, 20);
    f.mount(first, 240.0);
    let r4 = f.model.borrow().id_at(3);
    let field = f.ui.core().reserve_widget_id();
    f.ui.core()
        .set_widget_owner(field, Some(Rc::new(StandIn(f.model.clone()))));
    f.apply(vec![
        Mutation::Create {
            id: field,
            kind: WidgetKind::TextInput,
            parent: NativeParent::TableCell(CellKey::new(f.table, r4, ColumnId(2), 1)),
            props: Vec::new(),
            before: None,
        },
        Mutation::SetFrame {
            id: field,
            frame: Rect::new(0.0, 0.0, 10.0, 10.0),
        },
    ]);
    let remove = f.model.borrow_mut().remove(3, 1);
    let message = refusal(|| f.ui.apply_mutations(vec![remove]));
    assert!(message.contains("still hosts"), "{message}");
}

#[test]
fn releasing_a_row_that_still_hosts_a_widget_is_a_core_bug() {
    let mut f = Fixture::empty(3, 5);
    let first = f.model.borrow_mut().insert_n(0, 20);
    f.mount(first, 240.0);
    let r4 = f.model.borrow().id_at(3);
    let field = f.ui.core().reserve_widget_id();
    f.ui.core()
        .set_widget_owner(field, Some(Rc::new(StandIn(f.model.clone()))));
    f.apply(vec![
        Mutation::Create {
            id: field,
            kind: WidgetKind::TextInput,
            parent: NativeParent::TableCell(CellKey::new(f.table, r4, ColumnId(2), 1)),
            props: Vec::new(),
            before: None,
        },
        Mutation::SetFrame {
            id: field,
            frame: Rect::new(0.0, 0.0, 10.0, 10.0),
        },
    ]);
    let table = f.table;
    let message = refusal(|| {
        f.ui.apply_mutations(vec![Mutation::ReleaseRows {
            id: table,
            rows: vec![r4],
        }])
    });
    assert!(message.contains("still hosts"), "{message}");
}

#[test]
fn a_host_for_a_row_the_table_does_not_hold_is_a_core_bug() {
    let mut f = Fixture::new(1000, 240.0, 5);
    let far = f.model.borrow().id_at(900);
    let field = f.ui.core().reserve_widget_id();
    let table = f.table;
    let message = refusal(|| {
        f.ui.apply_mutations(vec![
            Mutation::Create {
                id: field,
                kind: WidgetKind::TextInput,
                parent: NativeParent::TableCell(CellKey::new(table, far, ColumnId(1), 1)),
                props: Vec::new(),
                before: None,
            },
            Mutation::SetFrame {
                id: field,
                frame: Rect::new(0.0, 0.0, 10.0, 10.0),
            },
        ])
    });
    assert!(message.contains("does not hold"), "{message}");
}

// ---------------------------------------------------------------------------
// A7. The anchor

/// 100 rows of 24pt, but the key at index 20 is 90pt and the key at 12
/// (index 15 after step 1's insertion) is 60pt. The viewport's top edge
/// cuts row 20 30pt below its top.
fn a7_fixture() -> Fixture {
    let mut f = Fixture::empty(1, 0);
    let first = f.model.borrow_mut().insert_n(0, 100);
    {
        let mut m = f.model.borrow_mut();
        m.keys[20].height = 90.0;
        m.keys[12].height = 60.0;
    }
    f.mount(first, 240.0);
    f.model.borrow_mut().overscan = 5;
    f.ui.scroll_table_to(f.table, 20);
    f.ui.scroll_table_by(f.table, 30.0);
    assert_eq!(f.ui.table(f.table).anchor(), Some((20, -30.0)));
    f.frames();
    f.clear_received();
    f
}

#[test]
fn a7_the_anchor() {
    let mut f = a7_fixture();
    let t = f.table;

    // 1. Three rows inserted at 5: row 20 becomes 23, still at -30.
    let before = f.ui.table(t).offset();
    let insert = f.model.borrow_mut().insert(5, &["n1", "n2", "n3"]);
    f.apply(vec![insert]);
    assert_eq!(f.ui.table(t).offset() - before, 72.0);
    assert_eq!(f.ui.table(t).anchor(), Some((23, -30.0)));
    assert_eq!(f.ui.table(t).visible(), Some(range(23, 9)));
    let held = f.held();
    assert!((18..=36).all(|i| held.contains(&i)), "{held:?}");
    assert!(!held.contains(&15));
    let frame = f.last_frame();
    assert_eq!((frame.rows[0].index, frame.rows[0].y), (23, -30.0));

    // 2. Scrolled up until row 19 is topmost at -10: the overscan of 4
    // brings in 15 to 17, and 15 is 60pt. Row 19 stays at -10.
    f.model.borrow_mut().overscan = 4;
    let to = f.ui.table(t).top_of(19) + 10.0;
    let before = to;
    f.ui.scroll_table_to_offset(t, to);
    assert_eq!(f.ui.table(t).anchor(), Some((19, -10.0)));
    assert!(f.held().contains(&15));
    assert_eq!(f.ui.table(t).height_of(15), 60.0);
    assert_eq!(f.ui.table(t).offset() - before, 36.0);
    let frame = f.last_frame();
    assert_eq!((frame.rows[0].index, frame.rows[0].y), (19, -10.0));
    assert_eq!(
        frame.rows.iter().map(|r| r.index).collect::<Vec<_>>(),
        (19..27).collect::<Vec<_>>()
    );

    // 3. Back until row 23 is topmost at -30; the table gets narrower and
    // row 23 wraps to 108pt: `TableModel`, `ForgetRowHeights` and
    // `PutRows` in one batch. Row 23 stays at -30; 24 starts at 78.
    let to = f.ui.table(t).top_of(23) + 30.0;
    f.ui.scroll_table_to_offset(t, to);
    assert_eq!(f.ui.table(t).anchor(), Some((23, -30.0)));
    let mut narrow = table_model(1);
    narrow.columns[0].width = 60.0;
    f.model.borrow_mut().keys[23].height = 108.0;
    let held = f.held();
    let put = f.model.borrow_mut().put(held);
    f.apply(vec![
        Mutation::SetProp {
            id: t,
            prop: Prop::TableModel(Box::new(narrow)),
        },
        Mutation::ForgetRowHeights { id: t },
        put,
    ]);
    assert_eq!(f.ui.table(t).anchor(), Some((23, -30.0)));
    let frame = f.last_frame();
    assert_eq!((frame.rows[0].index, frame.rows[0].y), (23, -30.0));
    assert_eq!((frame.rows[1].index, frame.rows[1].y), (24, 78.0));

    // 4. A filter removes row 23 and others (no selection, KeepTop): the
    // old row 24 is the nearest old successor that survives; it becomes
    // the anchor at its own place, 78, whatever its new index.
    let old24 = f.model.borrow().id_at(24);
    let keep: Vec<RowId> = f
        .model
        .borrow()
        .keys
        .iter()
        .enumerate()
        .filter(|(i, _)| i % 3 != 2 && *i != 23)
        .map(|(_, k)| k.id)
        .collect();
    let filter = f.model.borrow_mut().reset(keep, AnchorRule::KeepTop);
    f.apply(vec![filter]);
    let index = f.ui.table(t).index_of(old24).expect("held");
    assert_ne!(index, 24);
    assert_eq!(f.ui.table(t).anchor(), Some((index, 78.0)));
    let frame = f.last_frame();
    let row = frame.rows.iter().find(|r| r.index == index).unwrap();
    assert_eq!(row.y, 78.0);
}

#[test]
fn a7_a_reset_that_keeps_nothing_keeps_the_offset_clamped() {
    let mut f = a7_fixture();
    let t = f.table;
    let offset = f.ui.table(t).offset();
    // Nothing held survives: the offset stays.
    let held: BTreeSet<RowId> = f.model.borrow().held.clone();
    let keep: Vec<RowId> = f
        .model
        .borrow()
        .keys
        .iter()
        .map(|k| k.id)
        .filter(|id| !held.contains(id))
        .collect();
    let filter = f.model.borrow_mut().reset(keep, AnchorRule::KeepTop);
    f.apply(vec![filter]);
    assert_eq!(f.ui.table(t).offset(), offset);
    // Clamped to the new height when it shrinks below it.
    let few: Vec<RowId> = f
        .model
        .borrow()
        .keys
        .iter()
        .take(12)
        .map(|k| k.id)
        .collect();
    let filter = f.model.borrow_mut().reset(few, AnchorRule::KeepTop);
    f.apply(vec![filter]);
    let table = f.ui.table(t);
    assert_eq!(table.offset(), (table.content_height() - 240.0).max(0.0));
}

#[test]
fn a7_anchor_rules_override_one_edit() {
    let mut f = a7_fixture();
    let t = f.table;
    // KeepOffset: the plain offset stays when rows go in above.
    let offset = f.ui.table(t).offset();
    let m = {
        let mut m = f.model.borrow_mut();
        m.keys.splice(0..0, vec![]);
        let k = m.key("top");
        m.keys.insert(0, k);
        m.edit(
            RowEdit::Splice {
                at: 0,
                removed: 0,
                inserted: 1,
            },
            AnchorRule::KeepOffset,
        )
    };
    f.apply(vec![m]);
    assert_eq!(f.ui.table(t).offset(), offset);
    // Start: back to the top.
    let m = {
        let mut m = f.model.borrow_mut();
        let k = m.key("top 2");
        m.keys.insert(0, k);
        m.edit(
            RowEdit::Splice {
                at: 0,
                removed: 0,
                inserted: 1,
            },
            AnchorRule::Start,
        )
    };
    f.apply(vec![m]);
    assert_eq!(f.ui.table(t).offset(), 0.0);
    // StartIfAtStart at the start stays there; KeepRow keeps a row.
    let m = {
        let mut m = f.model.borrow_mut();
        let k = m.key("top 3");
        m.keys.insert(0, k);
        m.edit(
            RowEdit::Splice {
                at: 0,
                removed: 0,
                inserted: 1,
            },
            AnchorRule::StartIfAtStart,
        )
    };
    f.apply(vec![m]);
    assert_eq!(f.ui.table(t).offset(), 0.0);
    let r5 = f.model.borrow().id_at(5);
    let y5 = f.ui.table(t).top_of(5) - f.ui.table(t).offset();
    let m = {
        let mut m = f.model.borrow_mut();
        let k = m.key("top 4");
        m.keys.insert(0, k);
        m.edit(
            RowEdit::Splice {
                at: 0,
                removed: 0,
                inserted: 1,
            },
            AnchorRule::KeepRow(r5),
        )
    };
    f.apply(vec![m]);
    let table = f.ui.table(t);
    assert_eq!(table.top_of(6) - table.offset(), y5);
}

// ---------------------------------------------------------------------------
// §2.1, sentence by sentence

#[test]
fn a_splice_above_inside_and_below_the_held_rows_and_the_selection_shifts_them() {
    let mut f = a4_fixture(0);
    let t = f.table;
    assert_eq!(f.held(), (10..20).collect::<Vec<_>>());
    f.apply(vec![Mutation::SelectRows {
        id: t,
        ranges: vec![range(12, 3)],
        lead: Some(14),
    }]);
    let id12 = f.ui.table(t).row(12).unwrap().id;
    // Above: three rows at 2.
    let edit = f.model.borrow_mut().insert(2, &["a", "b", "c"]);
    f.apply(vec![edit]);
    assert_eq!(f.ui.table(t).index_of(id12), Some(15));
    assert_eq!(f.ui.table(t).selection, [range(15, 3)]);
    assert_eq!(f.ui.table(t).lead, Some(17));
    let held = f.held();
    assert!(held.contains(&13) && held.contains(&22), "{held:?}");
    // Inside: rows 15 and 16 removed, one inserted: they leave the
    // selection silently; the rest shifts.
    let gone = f.ui.table(t).row(16).unwrap().id;
    let edit = {
        let mut m = f.model.borrow_mut();
        let k = m.key("in");
        m.keys.splice(15..17, [k]);
        m.edit(
            RowEdit::Splice {
                at: 15,
                removed: 2,
                inserted: 1,
            },
            AnchorRule::KeepTop,
        )
    };
    f.apply(vec![edit]);
    assert_eq!(f.ui.table(t).index_of(id12), None);
    assert_eq!(f.ui.table(t).index_of(gone), None);
    assert_eq!(f.ui.table(t).selection, [range(16, 1)]);
    assert_eq!(f.ui.table(t).lead, Some(16));
    // Below: nothing moves.
    let before: Vec<(u32, RowId)> = f.ui.table(t).rows().map(|r| (r.index, r.id)).collect();
    let selection = f.ui.table(t).selection.clone();
    let edit = f.model.borrow_mut().insert(60, &["far"]);
    f.apply(vec![edit]);
    let after: Vec<(u32, RowId)> =
        f.ui.table(t)
            .rows()
            .map(|r| (r.index, r.id))
            .filter(|(i, _)| *i < 60)
            .collect();
    assert_eq!(
        after,
        before
            .into_iter()
            .filter(|(i, _)| *i < 60)
            .collect::<Vec<_>>()
    );
    assert_eq!(f.ui.table(t).selection, selection);
}

#[test]
fn a_move_carries_its_rows_their_heights_and_the_selection() {
    let mut f = Fixture::new(30, 240.0, 5);
    let t = f.table;
    f.model.borrow_mut().keys[2].height = 40.0;
    let put = f.model.borrow_mut().put([2]);
    f.apply(vec![
        put,
        Mutation::SelectRows {
            id: t,
            ranges: vec![range(2, 1)],
            lead: Some(2),
        },
    ]);
    let id = f.ui.table(t).row(2).unwrap().id;
    let edit = f.model.borrow_mut().move_rows(2, 1, 6);
    f.apply(vec![edit]);
    assert_eq!(f.ui.table(t).index_of(id), Some(6));
    assert_eq!(f.ui.table(t).height_of(6), 40.0);
    assert_eq!(f.ui.table(t).height_of(2), 24.0);
    assert_eq!(f.ui.table(t).selection, [range(6, 1)]);
}

#[test]
fn rows_visible_is_not_sent_when_neither_range_nor_revision_changed() {
    let mut f = Fixture::new(1000, 240.0, 5);
    f.clear_received();
    // Inputs and batches that change neither.
    f.ui.scroll_table_by(f.table, 0.0);
    f.ui.flush();
    f.apply(vec![Mutation::SetProp {
        id: f.table,
        prop: Prop::TableActivates(true),
    }]);
    // A scroll within row 0 keeps the range 0+11 (row 10 comes into view)
    // ... then back keeps 0+10: each sent once, never repeated.
    f.ui.scroll_table_by(f.table, 5.0);
    f.ui.scroll_table_by(f.table, 1.0);
    assert_eq!(f.visible_requests(), [(1, range(0, 11))]);
    // A new revision with the same range is sent.
    let edit = f.model.borrow_mut().insert(500, &["x"]);
    f.apply(vec![edit]);
    assert_eq!(f.visible_requests(), [(1, range(0, 11)), (2, range(0, 11))]);
}

#[test]
fn a_row_step_whose_reply_edits_the_table_again_stops_after_three_rounds() {
    let mut f = Fixture::new(100, 240.0, 5);
    f.frames();
    f.clear_received();
    // Each reply edits the table again (a new revision every time).
    f.model.borrow_mut().hook = Some(Box::new(|m, e| match e {
        Event::RowsVisible { .. } => {
            let mut out = m.answer(e);
            let n = m.keys.len() as u32;
            out.push(m.insert(n, &["more"]));
            Some(out)
        }
        _ => None,
    }));
    let edit = f.model.borrow_mut().insert(100, &["first"]);
    f.apply(vec![edit]);
    assert_eq!(f.visible_requests().len(), ROW_STEP_ROUNDS as usize);
    let report = f.ui.last_row_step();
    assert_eq!(report.rounds, 3);
    assert!(report.left_over, "what is left waits for the next frame");
    // One frame was drawn after the third round.
    assert_eq!(f.frames().len(), 1);
    // The next frame goes on.
    f.ui.flush();
    assert_eq!(f.visible_requests().len(), 2 * ROW_STEP_ROUNDS as usize);
}

#[test]
fn a_reply_that_puts_a_row_and_then_moves_it_refreshes_the_row_at_its_final_place() {
    let mut f = Fixture::new(100, 240.0, 0);
    let t = f.table;
    f.frames();
    // Release row 3, then answer the next request by putting it again and
    // moving it to 7 in the same reply.
    let r3 = f.model.borrow().id_at(3);
    f.model.borrow_mut().held.remove(&r3);
    f.apply(vec![Mutation::ReleaseRows {
        id: t,
        rows: vec![r3],
    }]);
    let mut once = true;
    f.model.borrow_mut().hook = Some(Box::new(move |m, e| match e {
        Event::RowWanted { .. } if once => {
            once = false;
            let put = m.put([3]);
            let moved = m.move_rows(3, 1, 7);
            Some(vec![put, moved])
        }
        _ => None,
    }));
    f.ui.want_row(t, 3);
    f.model.borrow_mut().hook = None;
    let frame = f.last_frame();
    let at = |i: u32| frame.rows.iter().find(|r| r.index == i).unwrap().clone();
    assert_eq!(at(7).id, Some(r3));
    assert_eq!(at(7).title, "row 3");
    assert_ne!(at(3).id, Some(r3), "never at its old index");
}

#[test]
fn an_accessibility_call_with_no_dispatcher_running_starts_it_and_answers_with_the_row() {
    let mut f = Fixture::new(1000, 240.0, 5);
    f.clear_received();
    let row = f.ui.accessibility_row(f.table, 700).expect("the row");
    assert_eq!(row.cells[0].text, "row 700");
    assert!(f
        .model
        .borrow()
        .received
        .iter()
        .any(|e| matches!(e, Event::RowWanted { index: 700, .. })));
    // A held row is answered from the cache, with no request.
    f.clear_received();
    assert!(f.ui.accessibility_row(f.table, 3).is_some());
    assert!(f.model.borrow().received.is_empty());
}

#[test]
fn locate_row_turns_an_id_or_a_name_into_a_position() {
    let mut f = Fixture::new(1000, 240.0, 5);
    let t = f.table;
    let id = f.model.borrow().id_at(777);
    let request = f.ui.locate_row(t, RowQuery::Id(id));
    assert_eq!(
        f.ui.table(t).located(request),
        Some((1, Some(RowRef::new(777, Some(id)))))
    );
    let request = f.ui.locate_row(
        t,
        RowQuery::Name {
            text: "row 5".into(),
            after: None,
        },
    );
    assert_eq!(f.ui.table(t).located(request).unwrap().1.unwrap().index, 5);
    // To realise it: locate, want, scroll.
    f.ui.want_row(t, 777);
    assert!(f.ui.table(t).row(777).is_some());
    f.apply(vec![Mutation::ScrollToRow {
        id: t,
        index: 777,
        align: RowAlign::Start,
    }]);
    let frame = f.last_frame();
    assert_eq!((frame.rows[0].index, frame.rows[0].y), (777, 0.0));
}

#[test]
fn scroll_to_a_row_that_is_not_held_aligns_again_with_the_real_heights() {
    let mut f = Fixture::new(1000, 240.0, 5);
    let t = f.table;
    // Rows 600..610 are taller than the estimate.
    for i in 590..610 {
        f.model.borrow_mut().keys[i].height = 30.0;
    }
    f.apply(vec![Mutation::ScrollToRow {
        id: t,
        index: 605,
        align: RowAlign::End,
    }]);
    let frame = f.last_frame();
    let last = frame.rows.last().unwrap();
    assert_eq!(last.index, 605);
    assert_eq!(last.y + f64::from(last.height), 240.0);
}

#[test]
fn heights_survive_release_and_a_reset_keeps_only_the_held_rows_heights() {
    let mut f = Fixture::new(100, 240.0, 0);
    let t = f.table;
    f.model.borrow_mut().keys[2].height = 50.0;
    f.model.borrow_mut().keys[3].height = 50.0;
    let put = f.model.borrow_mut().put([2, 3]);
    f.apply(vec![put]);
    let r2 = f.model.borrow().id_at(2);
    f.model.borrow_mut().held.remove(&r2);
    f.apply(vec![Mutation::ReleaseRows {
        id: t,
        rows: vec![r2],
    }]);
    assert!(f.ui.table(t).row(2).is_none());
    assert_eq!(f.ui.table(t).height_of(2), 50.0, "kept through ReleaseRows");
    // A reset keeps row 3 (held, and pinned so the reply to the new range
    // keeps it) and reverses: row 2's height goes back to
    // the estimate; row 3's goes with it.
    let r3 = f.model.borrow().id_at(3);
    f.model.borrow_mut().pinned.insert(r3);
    let mut order: Vec<RowId> = f.model.borrow().keys.iter().map(|k| k.id).collect();
    order.reverse();
    let reset = f.model.borrow_mut().reset(order, AnchorRule::Start);
    f.apply(vec![reset]);
    assert_eq!(f.ui.table(t).index_of(r3), Some(96));
    assert_eq!(f.ui.table(t).height_of(96), 50.0);
    assert_eq!(f.ui.table(t).height_of(97), 24.0, "row 2 was not held");
}

#[test]
fn core_bugs_panic_in_the_reference() {
    // A revision that skips.
    let mut f = Fixture::new(10, 240.0, 5);
    let t = f.table;
    let message = refusal(|| {
        f.ui.apply_mutations(vec![Mutation::EditRows {
            id: t,
            revision: 5,
            edit: RowEdit::Splice {
                at: 0,
                removed: 0,
                inserted: 1,
            },
            anchor: AnchorRule::KeepTop,
        }])
    });
    assert!(message.contains("revision 5 at revision 1"), "{message}");
    // An index out of range.
    let mut f = Fixture::new(10, 240.0, 5);
    let t = f.table;
    let message = refusal(|| {
        f.ui.apply_mutations(vec![Mutation::PutRows {
            id: t,
            rows: vec![TableRow::new(
                RowId(99),
                10,
                24.0,
                vec![TableCell::text("x")],
            )],
        }])
    });
    assert!(message.contains("row 10 of 10"), "{message}");
    // A wrong cell count.
    let mut f = Fixture::new(10, 240.0, 5);
    let t = f.table;
    let message = refusal(|| {
        f.ui.apply_mutations(vec![Mutation::PutRows {
            id: t,
            rows: vec![TableRow::new(RowId(99), 1, 24.0, Vec::new())],
        }])
    });
    assert!(message.contains("0 cells for 1 columns"), "{message}");
    // An empty column list.
    let mut f = Fixture::new(10, 240.0, 5);
    let t = f.table;
    let message = refusal(|| {
        f.ui.apply_mutations(vec![Mutation::SetProp {
            id: t,
            prop: Prop::TableModel(Box::new(TableModel::new(Vec::new(), 24.0))),
        }])
    });
    assert!(message.contains("no columns"), "{message}");
    // A selection out of range.
    let mut f = Fixture::new(10, 240.0, 5);
    let t = f.table;
    let message = refusal(|| {
        f.ui.apply_mutations(vec![Mutation::SelectRows {
            id: t,
            ranges: vec![range(8, 5)],
            lead: None,
        }])
    });
    assert!(message.contains("SelectRows"), "{message}");
}

#[test]
fn a_click_reports_the_native_selection_and_disabled_rows_are_answered() {
    let mut f = a5_fixture();
    f.ui.click_row(f.table, 2);
    assert_eq!(f.ui.table(f.table).selection, [range(2, 1)]);
    assert!(f.model.borrow().received.iter().any(|e| matches!(
        e,
        Event::RowSelectionChanged {
            revision: 4,
            lead: Some(RowRef { index: 2, .. }),
            ..
        }
    )));
    // A table that does not select reports the click with empty ranges
    // and the clicked row as lead.
    let mut none = table_model(1);
    none.selection = TableSelection::None;
    f.apply(vec![Mutation::SetProp {
        id: f.table,
        prop: Prop::TableModel(Box::new(none)),
    }]);
    f.clear_received();
    f.ui.click_row(f.table, 4);
    assert!(f.model.borrow().received.iter().any(|e| matches!(
        e,
        Event::RowSelectionChanged { ranges, lead: Some(RowRef { index: 4, .. }), .. } if ranges.is_empty()
    )));
}

#[test]
fn row_held_reaches_the_rows_core() {
    let mut f = Fixture::new(20, 240.0, 5);
    let r2 = f.model.borrow().id_at(2);
    f.ui.hold_row(f.table, r2, true);
    assert!(f.model.borrow().pinned.contains(&r2));
    // A pinned row is not released when it scrolls away.
    f.ui.scroll_table_to(f.table, 10);
    assert!(f.ui.table(f.table).index_of(r2).is_some());
    f.ui.hold_row(f.table, r2, false);
    assert!(!f.model.borrow().pinned.contains(&r2));
}

// ---------------------------------------------------------------------------
// The driver's readbacks on the headless reference

#[test]
fn the_headless_driver_reads_back_held_rows_selection_frames_and_frame_times() {
    use aluminium_core::inspect::BackendTestDriver;
    let mut f = Fixture::new(1000, 240.0, 5);
    // Rows 0 to 14 held (10 visible and an overscan of 5), at revision 1.
    let rows = BackendTestDriver::table_rows(&f.ui, f.table).unwrap();
    assert_eq!(
        rows.iter().map(|r| r.index).collect::<Vec<_>>(),
        (0..15).collect::<Vec<_>>()
    );
    assert_eq!(rows[3].title, "row 3");
    assert_eq!(rows[3].height, 24.0);
    let selection = BackendTestDriver::table_selection(&f.ui, f.table).unwrap();
    assert_eq!(selection.revision, f.ui.table(f.table).revision);
    assert!(selection.ranges.is_empty());
    // One frame so far, then none until something changes.
    assert_eq!(
        BackendTestDriver::presented(&mut f.ui, f.table)
            .unwrap()
            .len(),
        1
    );
    assert!(BackendTestDriver::presented(&mut f.ui, f.table)
        .unwrap()
        .is_empty());
    let times = BackendTestDriver::frame_times(&mut f.ui).unwrap();
    assert!(!times.is_empty());
    assert!(BackendTestDriver::frame_times(&mut f.ui)
        .unwrap()
        .is_empty());
    // Scrolling through the driver moves the visible rows.
    BackendTestDriver::scroll_table(&mut f.ui, f.table, 400).unwrap();
    let frame = BackendTestDriver::presented(&mut f.ui, f.table)
        .unwrap()
        .pop()
        .expect("a frame after the scroll");
    assert_eq!(frame.rows[0].index, 400);
    assert!(BackendTestDriver::scroll_table(&mut f.ui, f.table, 1000).is_err());
    // Anything else is refused by name.
    let nothing = WidgetId(999_999);
    assert!(BackendTestDriver::table_rows(&f.ui, nothing).is_err());
    assert!(BackendTestDriver::cells(&f.ui, f.table).is_err());
    assert!(BackendTestDriver::cell_text(&f.ui, f.table).is_err());
}

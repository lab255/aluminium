//! Appendix A's table traces and the sentences of `WAVE6.md` §2.1 that no
//! trace covers, against the headless reference (W6-A2), driven by a
//! scripted stand-in for the rows core: a [`WidgetOwner`] that holds the
//! keys, answers the row step's requests and resolves late events with
//! the core's [`EditLog`].

use aluminium_core::headless::{HeadlessUi, ROW_STEP_ROUNDS};
use aluminium_core::inspect::PresentedFrame;
use aluminium_core::protocol::*;
use aluminium_core::rows::{ActivationOutcome, EditLog, SelectionModel, SelectionOutcome};
use aluminium_core::runtime::{OwnerReply, WidgetOwner};
use aluminium_core::{App, Column, Window};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;

// ---------------------------------------------------------------------------
// The stand-in rows core

#[derive(Clone, Debug)]
struct RowKey {
    id: RowId,
    title: String,
    height: f32,
    enabled: bool,
    identifier: String,
}

/// Why the core keeps a row built (`WAVE6.md` §2.1, "The core pins").
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Pin {
    /// The platform said so (`RowHeld`).
    Platform,
    /// A hosted widget has the focus.
    Focus,
    /// A hosted widget has marked text.
    Marked,
    /// A hosted widget holds the pointer.
    Pointer,
    /// A popover is anchored in the row.
    Popover,
}

type Hook = Box<dyn FnMut(&mut Model, &Event) -> Option<Vec<Mutation>>>;

/// What the stand-in core knows: the keys in order, its edit log, what
/// the backend holds, the selection and what was activated.
struct Model {
    table: WidgetId,
    columns: usize,
    keys: Vec<RowKey>,
    log: EditLog,
    next_id: u64,
    /// Rows put before and after the visible range.
    overscan: u32,
    held: BTreeSet<RowId>,
    /// Learnt from events only.
    pins: BTreeSet<(RowId, Pin)>,
    /// The widgets in the rows' cells.
    hosts: BTreeMap<WidgetId, RowId>,
    /// The popover a click on a hosted button opens, once it is given an
    /// id: its widget, and the row it is anchored in while it is open.
    popover: Option<WidgetId>,
    popover_row: Option<RowId>,
    /// The rows and overscan last asked for: what stays built.
    wanted: (u32, u32),
    selection: SelectionModel,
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
            pins: BTreeSet::new(),
            hosts: BTreeMap::new(),
            popover: None,
            popover_row: None,
            wanted: (0, 0),
            selection: SelectionModel::new(TableSelection::Multiple),
            activated: Vec::new(),
            received: Vec::new(),
            hook: None,
        }
    }

    fn revision(&self) -> u64 {
        self.log.revision()
    }

    fn key(&mut self, title: &str) -> RowKey {
        self.next_id += 1;
        RowKey {
            id: RowId(self.next_id),
            title: title.into(),
            height: 24.0,
            enabled: true,
            identifier: String::new(),
        }
    }

    fn pinned(&self, row: RowId) -> bool {
        self.pins.iter().any(|(r, _)| *r == row)
    }

    fn pin(&mut self, row: RowId, why: Pin, on: bool) -> Vec<Mutation> {
        if on {
            self.pins.insert((row, why));
            return Vec::new();
        }
        self.pins.remove(&(row, why));
        self.release_excess()
    }

    /// What goes with the content of `rows`: the popovers anchored in them
    /// and the widgets they host. Before the message that ends the rows.
    fn destroy_hosts(&mut self, rows: &[RowId]) -> Vec<Mutation> {
        let mut out = Vec::new();
        if self.popover_row.is_some_and(|r| rows.contains(&r)) {
            self.popover_row = None;
            out.extend(self.popover.map(|id| Mutation::Destroy { id }));
        }
        let gone: Vec<WidgetId> = self
            .hosts
            .iter()
            .filter(|(_, r)| rows.contains(r))
            .map(|(id, _)| *id)
            .collect();
        // Leaf first: what is inside another was created after it.
        for id in gone.into_iter().rev() {
            self.hosts.remove(&id);
            out.push(Mutation::Destroy { id });
        }
        self.pins.retain(|(r, _)| !rows.contains(r));
        out
    }

    /// Release the held rows outside the wanted range that nothing pins.
    fn release_excess(&mut self) -> Vec<Mutation> {
        let (first, end) = self.wanted;
        let excess: Vec<RowId> = self
            .held
            .iter()
            .copied()
            .filter(|id| !self.pinned(*id) && self.live(*id).is_none_or(|i| i < first || i >= end))
            .collect();
        if excess.is_empty() {
            return Vec::new();
        }
        let mut out = self.destroy_hosts(&excess);
        self.held.retain(|id| !excess.contains(id));
        out.push(Mutation::ReleaseRows {
            id: self.table,
            rows: excess,
        });
        out
    }

    fn select_rows(&self) -> Mutation {
        Mutation::SelectRows {
            id: self.table,
            ranges: self.selection.ranges().to_vec(),
            lead: self.selection.lead(),
        }
    }

    /// The app removes `n` rows at `at`: what they host goes first.
    fn remove_with_hosts(&mut self, at: u32, n: u32) -> Vec<Mutation> {
        let rows: Vec<RowId> = (at..at + n).map(|i| self.id_at(i)).collect();
        let mut out = self.destroy_hosts(&rows);
        out.push(self.remove(at, n));
        out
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
        let mut row = TableRow::new(k.id, index, k.height, cells);
        row.enabled = k.enabled;
        row.identifier = k.identifier.clone();
        row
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
        self.pins.retain(|(id, _)| keys.iter().any(|k| k.id == *id));
        self.selection.apply_edit(&edit);
        Mutation::EditRows {
            id: self.table,
            revision,
            edit,
            anchor,
        }
    }

    fn insert_keys(&mut self, at: u32, keys: Vec<RowKey>) -> Mutation {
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
        let keys: Vec<RowKey> = titles.iter().map(|t| self.key(t)).collect();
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
        let moved: Vec<RowKey> = self
            .keys
            .drain(from as usize..(from + count) as usize)
            .collect();
        self.keys.splice(to as usize..to as usize, moved);
        self.edit(RowEdit::Move { from, count, to }, AnchorRule::KeepTop)
    }

    /// A sort or a filter: the keys in `order` (a key left out is
    /// removed), each held row that stays named with its new index.
    fn reset(&mut self, order: Vec<RowId>, anchor: AnchorRule) -> Mutation {
        let keys: Vec<RowKey> = order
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
                self.wanted = (first, end);
                let missing: Vec<u32> = (first..end)
                    .filter(|i| !self.held.contains(&self.id_at(*i)))
                    .collect();
                let mut out = Vec::new();
                if !missing.is_empty() {
                    out.push(self.put(missing));
                }
                out.extend(self.release_excess());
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
                let find = |after: &Option<RowId>, matches: &dyn Fn(&RowKey) -> bool| {
                    let start = after
                        .and_then(|a| self.live(a))
                        .map_or(0, |i| i as usize + 1);
                    let mut rest = self.keys.iter().enumerate().skip(start);
                    rest.find(|(_, k)| matches(k))
                        .map(|(i, k)| RowRef::new(i as u32, Some(k.id)))
                };
                let row = match query {
                    RowQuery::Id(id) => self.live(*id).map(|i| RowRef::new(i, Some(*id))),
                    RowQuery::Name { text, after } => find(after, &|k| k.title == *text),
                    RowQuery::Identifier { text, after } => find(after, &|k| k.identifier == *text),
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
                        let keys = &self.keys;
                        let taken_out = self
                            .selection
                            .native(mapped, lead, &mut |i| keys[i as usize].enabled);
                        if taken_out || *revision != current {
                            vec![self.select_rows()]
                        } else {
                            Vec::new()
                        }
                    }
                    _ => vec![self.select_rows()],
                }
            }
            Event::RowSelectIntent { intent, .. } => {
                let keys = &self.keys;
                let count = keys.len() as u32;
                let outcome = self
                    .selection
                    .intent(*intent, count, &mut |i| keys[i as usize].enabled);
                let mut out = Vec::new();
                if outcome.changed {
                    out.push(self.select_rows());
                }
                if let Some(index) = outcome.scroll_to {
                    out.push(Mutation::ScrollToRow {
                        id: self.table,
                        index,
                        align: RowAlign::Nearest,
                    });
                }
                out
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
                        .map(|i| &self.keys[i as usize])
                        .filter(|k| k.enabled)
                        .map(|k| k.title.clone())
                        .collect::<Vec<_>>();
                    if !titles.is_empty() {
                        self.activated.push(titles);
                    }
                }
                Vec::new()
            }
            Event::RowHeld { row, held, .. } => self.pin(*row, Pin::Platform, *held),
            // What the hosted widgets report is what pins their rows.
            Event::FocusChanged { id, focused } => match self.hosts.get(id) {
                Some(row) => self.pin(*row, Pin::Focus, *focused),
                None => Vec::new(),
            },
            Event::TextEdited(edit) => match self.hosts.get(&edit.id) {
                Some(row) => self.pin(*row, Pin::Marked, edit.composing),
                None => Vec::new(),
            },
            Event::Pointer(e) => match (self.hosts.get(&e.id), e.phase) {
                (Some(row), PointerPhase::Down) => self.pin(*row, Pin::Pointer, true),
                (Some(row), PointerPhase::Up | PointerPhase::Cancel) => {
                    self.pin(*row, Pin::Pointer, false)
                }
                _ => Vec::new(),
            },
            // A click on a hosted button opens its popover, and the next
            // closes it.
            Event::Clicked { id } => match (self.hosts.get(id).copied(), self.popover) {
                (Some(row), Some(popover)) if self.popover_row.is_none() => {
                    self.popover_row = Some(row);
                    self.pins.insert((row, Pin::Popover));
                    vec![
                        Mutation::Create {
                            id: popover,
                            kind: WidgetKind::Surface,
                            parent: NativeParent::Window(WINDOW),
                            props: Vec::new(),
                            before: None,
                        },
                        Mutation::SetFrame {
                            id: popover,
                            frame: Rect::new(300.0, 0.0, 80.0, 60.0),
                        },
                    ]
                }
                (Some(row), Some(popover)) => {
                    self.popover_row = None;
                    let mut out = vec![Mutation::Destroy { id: popover }];
                    out.extend(self.pin(row, Pin::Popover, false));
                    out
                }
                _ => Vec::new(),
            },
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
    fn event(&self, event: Event) -> OwnerReply {
        self.reply(event).into()
    }
}

impl StandIn {
    fn reply(&self, event: Event) -> Vec<Mutation> {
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
        let table = ui.core().reserve_widget_id(NativeParent::Window(WINDOW));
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

    /// Host a widget in column `column` of the row at `index`, as the core
    /// builds a cell's content: after the row's `PutRows`.
    fn host(
        &mut self,
        index: u32,
        column: u32,
        kind: WidgetKind,
        props: Vec<Prop>,
        frame: Rect,
    ) -> WidgetId {
        let row = self.model.borrow().id_at(index);
        let key = CellKey::new(self.table, row, ColumnId(column), 1);
        self.host_in(NativeParent::TableCell(key), row, kind, props, frame)
    }

    /// Host a widget in `parent`, in the content of row `row`'s cell.
    fn host_in(
        &mut self,
        parent: NativeParent,
        row: RowId,
        kind: WidgetKind,
        props: Vec<Prop>,
        frame: Rect,
    ) -> WidgetId {
        let id = self.ui.core().reserve_widget_id(parent);
        self.ui
            .core()
            .set_widget_owner(id, Some(Rc::new(StandIn(self.model.clone()))));
        self.model.borrow_mut().hosts.insert(id, row);
        self.apply(vec![
            Mutation::Create {
                id,
                kind,
                parent,
                props,
                before: None,
            },
            Mutation::SetFrame { id, frame },
        ]);
        id
    }

    /// The event the backend sends names `id`.
    fn heard(&self, id: WidgetId) -> bool {
        let name = format!("{id:?}");
        let model = self.model.borrow();
        model
            .received
            .iter()
            .any(|e| format!("{e:?}").contains(&name))
    }

    fn titles(&self, ranges: &[RowRange]) -> Vec<String> {
        let model = self.model.borrow();
        ranges
            .iter()
            .flat_map(|r| r.first..r.first + r.count)
            .map(|i| model.keys[i as usize].title.clone())
            .collect()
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
    let other = f.ui.core().reserve_widget_id(NativeParent::Window(WINDOW));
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
    // A row wanted at revision 4 is discarded
    // (`a_wanted_row_overtaken_by_an_edit_is_asked_for_again`).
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
    f.model
        .borrow_mut()
        .selection
        .set(vec![range(9, 1)], Some(9), &mut |_| true);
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
    let field = f.host(
        3,
        2,
        WidgetKind::TextInput,
        vec![Prop::Text(String::new())],
        Rect::new(2.0, 2.0, 80.0, 20.0),
    );
    assert!(!f.model.borrow().pinned(r4), "nothing pins it yet");
    f.apply(vec![Mutation::Focus { id: field }]);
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
    let remove = f.model.borrow_mut().remove_with_hosts(40, 1);
    f.apply(remove);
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
    let cell = NativeParent::TableCell(CellKey::new(f.table, r4, ColumnId(2), 1));
    let field = f.ui.core().reserve_widget_id(cell);
    f.ui.core()
        .set_widget_owner(field, Some(Rc::new(StandIn(f.model.clone()))));
    f.apply(vec![
        Mutation::Create {
            id: field,
            kind: WidgetKind::TextInput,
            parent: cell,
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
    let cell = NativeParent::TableCell(CellKey::new(f.table, r4, ColumnId(2), 1));
    let field = f.ui.core().reserve_widget_id(cell);
    f.ui.core()
        .set_widget_owner(field, Some(Rc::new(StandIn(f.model.clone()))));
    f.apply(vec![
        Mutation::Create {
            id: field,
            kind: WidgetKind::TextInput,
            parent: cell,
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
    let table = f.table;
    let cell = NativeParent::TableCell(CellKey::new(table, far, ColumnId(1), 1));
    let field = f.ui.core().reserve_widget_id(cell);
    let message = refusal(|| {
        f.ui.apply_mutations(vec![
            Mutation::Create {
                id: field,
                kind: WidgetKind::TextInput,
                parent: cell,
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
    // A name that occurs again, after the one found; then no more.
    let twin = f.model.borrow_mut().insert(900, &["row 5"]);
    f.apply(vec![twin]);
    let mut name = |after| {
        let text = "row 5".into();
        let request = f.ui.locate_row(t, RowQuery::Name { text, after });
        let (revision, row) = f.ui.table(t).located(request).unwrap();
        assert_eq!(revision, 2);
        row
    };
    let first = name(None).unwrap();
    assert_eq!(first.index, 5);
    let second = name(first.id).unwrap();
    assert_eq!(second.index, 900);
    assert_eq!(name(second.id), None);
    // An identifier, which is not a name.
    {
        let mut m = f.model.borrow_mut();
        m.keys[41].identifier = "invoice".into();
        m.keys[641].identifier = "invoice".into();
    }
    let mut identifier = |text: &str, after| {
        let text = text.into();
        let request = f.ui.locate_row(t, RowQuery::Identifier { text, after });
        f.ui.table(t).located(request).unwrap().1
    };
    let first = identifier("invoice", None).unwrap();
    assert_eq!(first.index, 41);
    let second = identifier("invoice", first.id).unwrap();
    assert_eq!(second.index, 641);
    assert_eq!(identifier("invoice", second.id), None);
    assert_eq!(identifier("row 5", None), None);
    // An id that has left the model.
    let gone = f.model.borrow().id_at(3);
    let remove = f.model.borrow_mut().remove(3, 1);
    f.apply(vec![remove]);
    let request = f.ui.locate_row(t, RowQuery::Id(gone));
    assert_eq!(f.ui.table(t).located(request), Some((3, None)));
    let insert = f.model.borrow_mut().insert(3, &["back"]);
    f.apply(vec![insert]);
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
    f.ui.hold_row(t, r3, true);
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
    // D is disabled: a click on it is answered with nothing selected, and
    // a Shift-click across it with the rest.
    f.model.borrow_mut().keys[3].enabled = false;
    let put = f.model.borrow_mut().put([3]);
    f.apply(vec![put]);
    f.ui.click_row(f.table, 3);
    assert_eq!(f.ui.table(f.table).selection, []);
    f.ui.click_row(f.table, 1);
    f.ui.click_row_with(f.table, 5, Modifiers::SHIFT);
    assert_eq!(
        f.titles(&f.ui.table(f.table).selection),
        ["B", "C", "E", "F"]
    );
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
    f.model
        .borrow_mut()
        .selection
        .set_mode(TableSelection::None);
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
    assert!(f.model.borrow().pinned(r2));
    // A pinned row is not released when it scrolls away.
    f.ui.scroll_table_to(f.table, 10);
    assert!(f.ui.table(f.table).index_of(r2).is_some());
    f.ui.hold_row(f.table, r2, false);
    assert!(!f.model.borrow().pinned(r2));
    assert!(f.ui.table(f.table).index_of(r2).is_none(), "released");
}

// ---------------------------------------------------------------------------
// Pins, learnt from what the hosted widgets report

/// Scroll away: `index`'s row stays built and mapped while `pinned`.
fn scrolled_away(f: &mut Fixture, index: u32, host: WidgetId, pinned: bool) {
    let row = f.model.borrow().id_at(index);
    f.ui.scroll_table_to(f.table, 500);
    assert_eq!(f.ui.table(f.table).index_of(row).is_some(), pinned);
    assert_eq!(f.ui.widgets.contains_key(&host), pinned);
    if pinned {
        assert!(!f.ui.host_placement(host).unwrap().1, "outside the clip");
        assert!(!f.ui.is_hidden(host), "and still mapped");
    }
}

fn pin_fixture() -> Fixture {
    let mut f = Fixture::empty(3, 5);
    let first = f.model.borrow_mut().insert_n(0, 1000);
    f.mount(first, 240.0);
    f
}

const IN_CELL: Rect = Rect {
    x: 2.0,
    y: 2.0,
    width: 80.0,
    height: 20.0,
};

#[test]
fn a_row_nothing_uses_is_released_with_its_hosts() {
    let mut f = pin_fixture();
    let field = f.host(3, 2, WidgetKind::TextInput, Vec::new(), IN_CELL);
    scrolled_away(&mut f, 3, field, false);
}

#[test]
fn focus_in_a_hosted_widget_pins_its_row_until_it_leaves_or_the_row_goes() {
    let mut f = pin_fixture();
    let field = f.host(3, 2, WidgetKind::TextInput, Vec::new(), IN_CELL);
    f.ui.focus(field);
    scrolled_away(&mut f, 3, field, true);
    // The focus moves to the table: the row goes at once.
    f.ui.focus(f.table);
    assert!(!f.ui.widgets.contains_key(&field));
    assert!(!f.held().contains(&3));
    // Removed while focused: the table takes the focus, and nothing is
    // heard of the field.
    f.ui.scroll_table_to(f.table, 0);
    let field = f.host(3, 2, WidgetKind::TextInput, Vec::new(), IN_CELL);
    f.ui.focus(field);
    f.clear_received();
    let remove = f.model.borrow_mut().remove_with_hosts(3, 1);
    f.apply(remove);
    assert_eq!(f.ui.focused(), Some(f.table));
    assert!(!f.heard(field));
    assert!(f.model.borrow().pins.is_empty());
}

#[test]
fn marked_text_pins_its_row_until_it_is_committed_or_the_row_goes() {
    let mut f = pin_fixture();
    // Marked text alone: the field was never focused here.
    let field = f.host(3, 2, WidgetKind::TextInput, Vec::new(), IN_CELL);
    f.ui.compose_text(field, "か");
    scrolled_away(&mut f, 3, field, true);
    f.ui.compose_text(field, "かな");
    assert!(f.held().contains(&3), "still composing");
    f.ui.commit_text(field, "仮名");
    assert!(!f.ui.widgets.contains_key(&field), "released");
    // Removed while composing: the composition is cancelled with it.
    f.ui.scroll_table_to(f.table, 0);
    let field = f.host(3, 2, WidgetKind::TextInput, Vec::new(), IN_CELL);
    f.ui.compose_text(field, "か");
    f.clear_received();
    let remove = f.model.borrow_mut().remove_with_hosts(3, 1);
    f.apply(remove);
    assert!(!f.heard(field));
    assert!(f.model.borrow().pins.is_empty());
}

#[test]
fn a_pointer_held_in_a_hosted_widget_pins_its_row_until_it_is_let_go_or_the_row_goes() {
    let mut f = pin_fixture();
    let drag = || vec![Prop::PointerEvents(PointerMask::PRESS | PointerMask::DRAG)];
    let handle = f.host(3, 2, WidgetKind::Surface, drag(), IN_CELL);
    // Pressed where it is drawn: column 2 starts at 100, row 3 at 72.
    let at = (100.0 + 2.0 + 5.0, 72.0 + 2.0 + 5.0);
    let hit =
        f.ui.pointer_down(WINDOW, at.0, at.1, PointerButton::Primary);
    assert_eq!(hit, Some(handle));
    assert_eq!(f.ui.pointer_capture(), Some(handle));
    scrolled_away(&mut f, 3, handle, true);
    // The drag goes on reaching it.
    f.clear_received();
    f.ui.pointer_move(WINDOW, 10.0, 10.0);
    assert!(f.heard(handle));
    f.ui.pointer_up(WINDOW, 10.0, 10.0, PointerButton::Primary);
    assert!(!f.ui.widgets.contains_key(&handle), "released");
    // The system taking the pointer away lets go of it too.
    f.ui.scroll_table_to(f.table, 0);
    let handle = f.host(3, 2, WidgetKind::Surface, drag(), IN_CELL);
    f.ui.pointer_down(WINDOW, at.0, at.1, PointerButton::Primary);
    scrolled_away(&mut f, 3, handle, true);
    f.ui.pointer_cancel();
    assert!(!f.ui.widgets.contains_key(&handle), "released");
    // Removed while held: the pointer is released, and no event comes.
    f.ui.scroll_table_to(f.table, 0);
    let handle = f.host(3, 2, WidgetKind::Surface, drag(), IN_CELL);
    f.ui.pointer_down(WINDOW, at.0, at.1, PointerButton::Primary);
    f.clear_received();
    let remove = f.model.borrow_mut().remove_with_hosts(3, 1);
    f.apply(remove);
    assert_eq!(f.ui.pointer_capture(), None);
    f.ui.pointer_up(WINDOW, at.0, at.1, PointerButton::Primary);
    assert!(!f.heard(handle));
    assert!(f.model.borrow().pins.is_empty());
}

#[test]
fn a_popover_anchored_in_a_row_pins_it_until_it_closes_or_the_row_goes() {
    use aluminium_core::inspect::NativeAction;
    let mut f = pin_fixture();
    let popover = f.ui.core().reserve_widget_id(NativeParent::Window(WINDOW));
    f.ui.core()
        .set_widget_owner(popover, Some(Rc::new(StandIn(f.model.clone()))));
    f.model.borrow_mut().popover = Some(popover);
    let more = f.host(3, 2, WidgetKind::Button, Vec::new(), IN_CELL);
    f.ui.perform(more, &NativeAction::Click).unwrap();
    assert!(f.ui.widgets.contains_key(&popover), "open");
    scrolled_away(&mut f, 3, more, true);
    f.ui.perform(more, &NativeAction::Click).unwrap();
    assert!(!f.ui.widgets.contains_key(&popover), "closed");
    assert!(!f.ui.widgets.contains_key(&more), "and the row released");
    // Removed while it is open: it closes with the row.
    f.ui.scroll_table_to(f.table, 0);
    let more = f.host(3, 2, WidgetKind::Button, Vec::new(), IN_CELL);
    f.ui.perform(more, &NativeAction::Click).unwrap();
    f.clear_received();
    let remove = f.model.borrow_mut().remove_with_hosts(3, 1);
    f.apply(remove);
    assert!(!f.ui.widgets.contains_key(&popover));
    assert!(!f.heard(more) && !f.heard(popover));
    assert!(f.model.borrow().pins.is_empty());
}

#[test]
fn hosted_widgets_are_where_they_are_drawn_for_the_driver_too() {
    let mut f = pin_fixture();
    // Created out of reading order.
    let low = f.host(4, 3, WidgetKind::TextInput, Vec::new(), IN_CELL);
    let right = f.host(3, 3, WidgetKind::TextInput, Vec::new(), IN_CELL);
    let left = f.host(3, 2, WidgetKind::TextInput, Vec::new(), IN_CELL);
    // The table itself is not at the window's corner.
    f.apply(vec![Mutation::SetFrame {
        id: f.table,
        frame: Rect::new(20.0, 10.0, 300.0, 240.0),
    }]);
    // Columns are 100 wide, rows 24 tall.
    let at = |f: &Fixture, id| {
        let r = f.ui.absolute_frame(id);
        (r.x, r.y, r.width, r.height)
    };
    assert_eq!(at(&f, left), (122.0, 84.0, 80.0, 20.0));
    assert_eq!(at(&f, right), (222.0, 84.0, 80.0, 20.0));
    assert_eq!(at(&f, low), (222.0, 108.0, 80.0, 20.0));
    for id in [left, right, low] {
        let (x, y, ..) = at(&f, id);
        assert_eq!(f.ui.hit_test(WINDOW, x + 1.0, y + 1.0), Some(id));
        // The placement is the same, in the table's coordinates.
        let (frame, _) = f.ui.host_placement(id).unwrap();
        assert_eq!((frame.x + 20.0, frame.y + 10.0), (x, y));
    }
    assert_eq!(f.ui.hit_test(WINDOW, 30.0, 90.0), Some(f.table));
    // It moves with the rows, and Tab goes through them as they read.
    f.ui.scroll_table_by(f.table, 24.0);
    assert_eq!(at(&f, left), (122.0, 60.0, 80.0, 20.0));
    f.ui.focus(f.table);
    let mut seen = Vec::new();
    for _ in 0..3 {
        f.ui.tab(WINDOW, true);
        seen.extend(f.ui.focused());
    }
    assert_eq!(seen, [left, right, low]);
}

// ---------------------------------------------------------------------------
// Keys and clicks, from the window

fn activating(f: &mut Fixture) {
    f.apply(vec![Mutation::SetProp {
        id: f.table,
        prop: Prop::TableActivates(true),
    }]);
    f.ui.focus(f.table);
}

#[test]
fn return_in_a_focused_table_activates_the_selected_row_not_the_lead() {
    let mut f = a5_fixture();
    activating(&mut f);
    f.ui.click_row(f.table, 2);
    // ⌘-click adds and takes out row 3: C is selected, the lead is on D.
    f.ui.click_row_with(f.table, 3, Modifiers::PRIMARY);
    f.ui.click_row_with(f.table, 3, Modifiers::PRIMARY);
    assert_eq!(f.ui.table(f.table).selection, [range(2, 1)]);
    assert_eq!(f.ui.table(f.table).lead, Some(3));
    let taken = f.ui.press_key(WINDOW, Key::Enter, Modifiers::NONE);
    assert_eq!(taken, Some(f.table));
    assert_eq!(f.model.borrow().activated, [vec!["C".to_string()]]);
    // Several: as they are selected.
    f.ui.click_row_with(f.table, 5, Modifiers::SHIFT);
    f.ui.press_key(WINDOW, Key::Enter, Modifiers::NONE);
    assert_eq!(
        f.model.borrow().activated[1],
        ["D", "E", "F"].map(String::from)
    );
}

#[test]
fn return_goes_on_to_the_default_button_when_the_table_would_activate_nothing() {
    use aluminium_core::prelude::*;
    let pressed = signal(0);
    let ui = HeadlessUi::new(App::new().window(Window::new("t", move || {
        Column::new()
            .child(
                Button::new("OK")
                    .role(ButtonRole::Default)
                    .on_click(move || pressed.update(|n| *n += 1)),
            )
            .into()
    })));
    let table = ui.core().reserve_widget_id(NativeParent::Window(WINDOW));
    let model = Rc::new(RefCell::new(Model::new(table, 1, 5)));
    ui.core()
        .set_widget_owner(table, Some(Rc::new(StandIn(model.clone()))));
    let mut f = Fixture { ui, model, table };
    let first = f.model.borrow_mut().insert_n(0, 20);
    f.mount(first, 240.0);
    f.ui.focus(table);
    f.ui.click_row(table, 2);
    let key = |f: &mut Fixture| {
        f.ui.press_key(WINDOW, Key::Enter, Modifiers::NONE);
        (pressed.get(), f.model.borrow().activated.len())
    };
    assert_eq!(key(&mut f), (1, 0), "TableActivates is false");
    activating(&mut f);
    assert_eq!(key(&mut f), (1, 1), "the table took it");
    // The row taken out again: the lead is there, but nothing is selected.
    f.ui.click_row_with(table, 2, Modifiers::PRIMARY);
    assert_eq!(f.ui.table(table).lead, Some(2));
    assert_eq!(key(&mut f), (2, 1), "nothing is selected");
}

#[test]
fn return_in_a_table_that_does_not_select_activates_the_row_last_clicked() {
    let mut f = a5_fixture();
    let mut none = table_model(1);
    none.selection = TableSelection::None;
    f.model
        .borrow_mut()
        .selection
        .set_mode(TableSelection::None);
    f.apply(vec![Mutation::SetProp {
        id: f.table,
        prop: Prop::TableModel(Box::new(none)),
    }]);
    activating(&mut f);
    f.ui.click_row(f.table, 4);
    f.ui.press_key(WINDOW, Key::Enter, Modifiers::NONE);
    assert_eq!(f.model.borrow().activated, [vec!["E".to_string()]]);
}

#[test]
fn the_keys_of_a_focused_table_move_extend_and_toggle_the_selection() {
    let mut f = Fixture::new(100, 240.0, 5);
    let t = f.table;
    f.ui.focus(t);
    let press = |f: &mut Fixture, key, modifiers| {
        assert_eq!(f.ui.press_key(WINDOW, key, modifiers), Some(t), "{key:?}");
        let table = f.ui.table(t);
        (table.selection.clone(), table.lead)
    };
    let none = Modifiers::NONE;
    let shift = Modifiers::SHIFT;
    assert_eq!(
        press(&mut f, Key::ArrowDown, none),
        (vec![range(0, 1)], Some(0))
    );
    assert_eq!(
        press(&mut f, Key::ArrowDown, none),
        (vec![range(1, 1)], Some(1))
    );
    assert_eq!(
        press(&mut f, Key::ArrowDown, shift),
        (vec![range(1, 2)], Some(2))
    );
    assert_eq!(
        press(&mut f, Key::ArrowUp, none),
        (vec![range(1, 1)], Some(1))
    );
    // A page is the ten rows in view.
    assert_eq!(
        press(&mut f, Key::PageDown, none),
        (vec![range(11, 1)], Some(11))
    );
    assert!(f.ui.table(t).visible().unwrap().contains(11), "in view");
    assert_eq!(
        press(&mut f, Key::End, none),
        (vec![range(99, 1)], Some(99))
    );
    assert_eq!(
        press(&mut f, Key::PageUp, shift),
        (vec![range(89, 11)], Some(89))
    );
    assert_eq!(press(&mut f, Key::Home, none), (vec![range(0, 1)], Some(0)));
    let all = press(&mut f, Key::Character('a'), Modifiers::PRIMARY).0;
    assert_eq!(all, [range(0, 100)]);
    // Escape is not the table's.
    assert_eq!(f.ui.press_key(WINDOW, Key::Escape, none), None);
}

#[test]
fn an_arrow_key_never_selects_a_disabled_row_a_click_left_the_lead_on() {
    let mut f = a5_fixture();
    let t = f.table;
    f.model.borrow_mut().keys[9].enabled = false;
    let put = f.model.borrow_mut().put([9]);
    f.apply(vec![put]);
    f.ui.focus(t);
    f.ui.click_row(t, 9);
    assert_eq!(f.ui.table(t).lead, Some(9));
    f.ui.press_key(WINDOW, Key::ArrowDown, Modifiers::NONE);
    assert_eq!(f.titles(&f.ui.table(t).selection), ["I"]);
    assert_eq!(f.ui.table(t).lead, Some(8));
    // Nothing below I is enabled: it stays there.
    f.ui.press_key(WINDOW, Key::ArrowDown, Modifiers::NONE);
    assert_eq!(f.titles(&f.ui.table(t).selection), ["I"]);
}

#[test]
fn a_double_click_activates_the_row_clicked_whatever_its_selection_handler_does() {
    // The handler replaces the row at the same place: the row clicked is
    // gone, and the new one is not activated.
    let mut f = a5_fixture();
    f.model.borrow_mut().hook = Some(Box::new(|m, e| {
        matches!(e, Event::RowSelectionChanged { .. }).then(|| vec![m.replace(2, &["New"])])
    }));
    f.ui.double_click_row(f.table, 2);
    assert!(f.model.borrow().activated.is_empty());
    // The handler moves the row: it is still the one activated.
    let mut f = a5_fixture();
    f.model.borrow_mut().hook = Some(Box::new(|m, e| {
        matches!(e, Event::RowSelectionChanged { .. }).then(|| vec![m.move_rows(2, 1, 6)])
    }));
    let shown = f.ui.table(f.table).revision;
    f.ui.double_click_row(f.table, 2);
    assert_eq!(f.model.borrow().activated, [vec!["C".to_string()]]);
    // It says so in the terms of the rows the user saw.
    let sent = f
        .model
        .borrow()
        .received
        .iter()
        .rev()
        .find_map(|e| match e {
            Event::RowsActivated { revision, .. } => Some(*revision),
            _ => None,
        });
    assert_eq!(sent, Some(shown));
    assert_ne!(f.ui.table(f.table).revision, shown);
    // The handler destroys the table: nothing more happens.
    let mut f = a5_fixture();
    let t = f.table;
    f.model.borrow_mut().hook = Some(Box::new(move |_, e| {
        matches!(e, Event::RowSelectionChanged { .. }).then(|| vec![Mutation::Destroy { id: t }])
    }));
    f.ui.double_click_row(t, 2);
    assert!(!f.ui.has_table(t));
    assert!(f.model.borrow().activated.is_empty());
}

/// The fixture's table.
const TABLE: WidgetId = WidgetId(1);

/// What `keys` say, one after the other, on a focused table that selects
/// several rows. A focused table's keys are those of every native one
/// (§3.5).
fn said_by(keys: &[(Key, Modifiers)]) -> Vec<Vec<Event>> {
    let mut f = a5_fixture();
    let mut model = table_model(1);
    model.selection = TableSelection::Multiple;
    f.apply(vec![Mutation::SetProp {
        id: f.table,
        prop: Prop::TableModel(Box::new(model)),
    }]);
    assert_eq!(f.table, TABLE);
    f.ui.click_row(TABLE, 1);
    let mut press = |(key, modifiers): &(Key, Modifiers)| {
        let before = f.model.borrow().received.len();
        f.ui.press_key(WINDOW, *key, *modifiers);
        f.model.borrow().received[before..].to_vec()
    };
    keys.iter().map(&mut press).collect()
}

fn typed(text: &str) -> Vec<Event> {
    let text = text.to_string();
    vec![Event::TableTypeSelect { id: TABLE, text }]
}

#[test]
fn space_goes_on_with_a_typed_prefix_and_is_not_the_tables_alone() {
    let plain = [
        Key::Space,
        Key::Character('m'),
        Key::Space,
        Key::Character('2'),
    ];
    let said = said_by(&plain.map(|key| (key, Modifiers::NONE)));
    assert_eq!(said, [vec![], typed("m"), typed("m "), typed("m 2")]);
}

#[test]
fn select_all_works_with_caps_lock_on() {
    let all = Event::RowSelectIntent {
        id: TABLE,
        intent: SelectIntent::All,
    };
    let keys = ['a', 'A'].map(|c| (Key::Character(c), Modifiers::PRIMARY));
    assert_eq!(said_by(&keys), [vec![all.clone()], vec![all]]);
}

#[test]
fn a_control_character_is_no_typing() {
    let keys = ['\u{7}', 'm'].map(|c| (Key::Character(c), Modifiers::NONE));
    assert_eq!(said_by(&keys), [vec![], typed("m")]);
}

// ---------------------------------------------------------------------------
// Scrolling and edits, one after the other

#[test]
fn a_viewport_edge_in_a_gap_shows_the_rows_that_meet_it() {
    let mut f = Fixture::empty(1, 0);
    let first = f.model.borrow_mut().insert_n(0, 50);
    let mut gaps = table_model(1);
    gaps.row_gap = 8.0;
    f.mount(first, 24.0);
    let t = f.table;
    f.apply(vec![Mutation::SetProp {
        id: t,
        prop: Prop::TableModel(Box::new(gaps)),
    }]);
    // Rows are 24 tall every 32. The edge at 26 is below row 0's end.
    f.ui.scroll_table_to_offset(t, 26.0);
    assert_eq!(f.ui.table(t).visible(), Some(range(1, 1)));
    assert_eq!(f.last_frame().rows[0].index, 1);
    // An edit above keeps row 1 where it is, 6 below the edge.
    let insert = f.model.borrow_mut().insert(0, &["top"]);
    f.apply(vec![insert]);
    assert_eq!(f.ui.table(t).top_of(2) - f.ui.table(t).offset(), 6.0);
    // Four points inside a gap: no row is in view, and none is asked for.
    f.apply(vec![Mutation::SetFrame {
        id: t,
        frame: Rect::new(0.0, 0.0, 300.0, 4.0),
    }]);
    f.clear_received();
    f.ui.scroll_table_to_offset(t, 26.0);
    assert_eq!(f.ui.table(t).visible(), None);
    assert_eq!(f.visible_requests(), []);
}

#[test]
fn an_anchor_override_ends_with_its_edit() {
    let mut f = Fixture::new(100, 240.0, 5);
    let t = f.table;
    f.ui.scroll_table_to(t, 10);
    let kept = f.model.borrow().id_at(15);
    // Row 15 stays while a row goes in between it and the top edge.
    let edit = {
        let mut m = f.model.borrow_mut();
        let k = m.key("between");
        m.keys.insert(12, k);
        m.edit(
            RowEdit::Splice {
                at: 12,
                removed: 0,
                inserted: 1,
            },
            AnchorRule::KeepRow(kept),
        )
    };
    let place = |f: &Fixture, id| {
        let table = f.ui.table(t);
        table.top_of(table.index_of(id).unwrap()) - table.offset()
    };
    let before = place(&f, kept);
    f.apply(vec![edit]);
    assert_eq!(place(&f, kept), before);
    let offset = f.ui.table(t).offset();
    assert_eq!(offset, 264.0);
    // The next ordinary insertion at the same place is below the topmost
    // row: nothing above it moves.
    let edit = f.model.borrow_mut().insert(12, &["again"]);
    f.apply(vec![edit]);
    assert_eq!(f.ui.table(t).offset(), offset);
    // Also when both are in one batch.
    let mut f = Fixture::new(100, 240.0, 5);
    f.ui.scroll_table_to(f.table, 10);
    let kept = f.model.borrow().id_at(15);
    let edits = {
        let mut m = f.model.borrow_mut();
        let k = m.key("between");
        m.keys.insert(12, k);
        let edit = RowEdit::Splice {
            at: 12,
            removed: 0,
            inserted: 1,
        };
        let first = m.edit(edit, AnchorRule::KeepRow(kept));
        vec![first, m.insert(12, &["again"])]
    };
    f.apply(edits);
    assert_eq!(f.ui.table(f.table).offset(), 264.0);
}

#[test]
fn a_scroll_to_a_row_follows_the_row_through_later_edits_of_the_batch() {
    let scroll = |f: &Fixture, index| Mutation::ScrollToRow {
        id: f.table,
        index,
        align: RowAlign::Start,
    };
    let top = |f: &mut Fixture| f.last_frame().rows[0].clone();
    // A move takes it along, to where its height is known only later.
    let mut f = Fixture::new(1000, 240.0, 5);
    let row = f.model.borrow().id_at(40);
    let to = scroll(&f, 40);
    let moved = f.model.borrow_mut().move_rows(40, 1, 60);
    f.apply(vec![to, moved]);
    assert_eq!((top(&mut f).index, top_id(&mut f)), (60, Some(row)));
    // An insertion above shifts it.
    let mut f = Fixture::new(1000, 240.0, 5);
    let row = f.model.borrow().id_at(40);
    let to = scroll(&f, 40);
    let insert = f.model.borrow_mut().insert(3, &["a", "b"]);
    f.apply(vec![to, insert]);
    assert_eq!((top(&mut f).index, top_id(&mut f)), (42, Some(row)));
    // Its removal ends it: the edit's own rule places the rows, and the
    // next one stays where the scroll had put it, one row down.
    let mut f = Fixture::new(1000, 240.0, 5);
    let next = f.model.borrow().id_at(41);
    let to = scroll(&f, 40);
    let remove = f.model.borrow_mut().remove(40, 1);
    f.apply(vec![to, remove]);
    let frame = f.last_frame();
    let row = frame.rows.iter().find(|r| r.id == Some(next)).unwrap();
    assert_eq!(row.y, 24.0);
    // Going to the start afterwards wins.
    let mut f = Fixture::new(1000, 240.0, 5);
    let to = scroll(&f, 40);
    let start = {
        let mut m = f.model.borrow_mut();
        let k = m.key("top");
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
    f.apply(vec![to, start]);
    assert_eq!(f.ui.table(f.table).offset(), 0.0);
}

/// The id of the topmost row now.
fn top_id(f: &mut Fixture) -> Option<RowId> {
    let table = f.ui.table(f.table);
    let first = table.visible()?.first;
    table.row(first).map(|r| r.id)
}

#[test]
fn a_scroll_to_a_held_row_is_over_with_its_frame() {
    // Every row is held: nothing is asked for, and a later edit's reply
    // does not scroll there again.
    let mut f = Fixture::new(30, 240.0, 30);
    let t = f.table;
    f.apply(vec![Mutation::ScrollToRow {
        id: t,
        index: 12,
        align: RowAlign::Start,
    }]);
    f.apply(vec![Mutation::ScrollToRow {
        id: t,
        index: 5,
        align: RowAlign::Nearest,
    }]);
    assert_eq!(f.ui.table(t).offset(), 5.0 * 24.0);
    f.ui.want_row(t, 0);
    let insert = f.model.borrow_mut().insert(6, &["x"]);
    f.apply(vec![insert]);
    assert_eq!(f.ui.table(t).offset(), 5.0 * 24.0);
}

#[test]
fn a_wanted_row_overtaken_by_an_edit_is_asked_for_again_at_the_new_revision() {
    let mut f = Fixture::new(1000, 240.0, 5);
    let t = f.table;
    let wanted = f.model.borrow().id_at(700);
    // Handling the request runs app work first: nine rows go in above,
    // so the request is at an old revision and is discarded.
    let mut once = true;
    f.model.borrow_mut().hook = Some(Box::new(move |m, e| match e {
        Event::RowWanted { .. } if once => {
            once = false;
            let mut out: Vec<Mutation> = (0..9).map(|_| m.insert(0, &["n"])).collect();
            out.extend(m.answer(e));
            Some(out)
        }
        _ => None,
    }));
    f.clear_received();
    let row = f.ui.accessibility_row(t, 700);
    assert!(row.is_none(), "700 is another row now");
    let asked: Vec<(u64, u32)> = f
        .model
        .borrow()
        .received
        .iter()
        .filter_map(|e| match e {
            Event::RowWanted {
                revision, index, ..
            } => Some((*revision, *index)),
            _ => None,
        })
        .collect();
    assert_eq!(asked, [(1, 700), (10, 709)]);
    assert_eq!(f.ui.table(t).index_of(wanted), Some(709));
}

#[test]
fn a_lookup_inside_a_batch_reads_the_cache_and_asks_in_the_step() {
    let mut f = Fixture::new(1000, 240.0, 5);
    let t = f.table;
    f.clear_received();
    type Seen = Rc<RefCell<Vec<(Option<String>, usize)>>>;
    let seen: Seen = Rc::default();
    // An accessibility client's call lands while the batch is applied.
    let (log, model) = (seen.clone(), f.model.clone());
    let look = move |ui: &mut HeadlessUi| {
        for index in [3, 700] {
            let row = ui.accessibility_row(t, index);
            let asked = model.borrow().received.len();
            log.borrow_mut()
                .push((row.map(|r| r.cells[0].text.clone()), asked));
        }
    };
    f.ui.during_next_batch(look);
    let insert = f.model.borrow_mut().insert(1000, &["end"]);
    f.apply(vec![insert]);
    // The held row, and nothing for the other: no event from inside.
    assert_eq!(*seen.borrow(), [(Some("row 3".to_string()), 0), (None, 0)]);
    // The step after the batch asked for it, at the revision it reached.
    let wanted = |f: &Fixture, at: u64, row: u32| {
        let model = f.model.borrow();
        let asked = model.received.iter().any(|e| {
            matches!(e, Event::RowWanted { revision, index, .. }
                if (*revision, *index) == (at, row))
        });
        asked
    };
    assert!(wanted(&f, 2, 700));

    // The same while the dispatcher applies a reply.
    seen.borrow_mut().clear();
    let (log, model) = (seen.clone(), f.model.clone());
    f.ui.during_next_batch(move |ui| {
        let before = model.borrow().received.len();
        let row = ui.accessibility_row(t, 900);
        let asked = model.borrow().received.len() - before;
        log.borrow_mut()
            .push((row.map(|r| r.cells[0].text.clone()), asked));
    });
    f.ui.scroll_table_to(t, 400);
    assert_eq!(*seen.borrow(), [(None, 0)]);
    assert!(wanted(&f, 2, 900));
}

#[test]
fn offsets_past_sixteen_million_points_keep_whole_points() {
    // A million rows of 24 points; f32 has steps of 2 from 16,777,216.
    let mut f = Fixture::new(1_000_000, 240.0, 5);
    let t = f.table;
    let first = 800_001;
    f.ui.scroll_table_to(t, first);
    f.ui.scroll_table_by(t, 1.0);
    assert_eq!(f.ui.table(t).offset(), 19_200_025.0);
    let frame = f.last_frame();
    let places: Vec<(u32, f64)> = frame.rows.iter().map(|r| (r.index, r.y)).collect();
    let want: Vec<(u32, f64)> = (0..11)
        .map(|i| (first + i, 24.0 * f64::from(i) - 1.0))
        .collect();
    assert_eq!(places, want);
    // The anchor's row stays to the point when one goes in above.
    let edit = f.model.borrow_mut().insert(0, &["top"]);
    f.apply(vec![edit]);
    assert_eq!(f.ui.table(t).offset(), 19_200_049.0);
    assert_eq!(f.last_frame().rows[0].y, -1.0);
    // A host there is at its row's place.
    let host = f.host(first + 2, 1, WidgetKind::TextInput, Vec::new(), IN_CELL);
    assert_eq!(f.ui.host_placement(host).unwrap().0.y, 25.0);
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

// ---------------------------------------------------------------------------
// The pointer, by window coordinates

/// Press and release the primary button at `at`, the `count`th click there.
fn click_at(f: &mut Fixture, at: (f32, f32), modifiers: Modifiers, count: u32) {
    let hit =
        f.ui.pointer_down_with(WINDOW, at.0, at.1, PointerButton::Primary, modifiers, count);
    assert_eq!(hit, Some(f.table), "the table is under {at:?}");
    f.ui.pointer_up(WINDOW, at.0, at.1, PointerButton::Primary);
}

/// `a5_fixture` away from the window's corner, activated as `activation`
/// says.
fn clickable(activation: RowActivation) -> Fixture {
    let mut f = a5_fixture();
    let mut model = table_model(1);
    model.activation = activation;
    f.apply(vec![
        Mutation::SetProp {
            id: f.table,
            prop: Prop::TableModel(Box::new(model)),
        },
        Mutation::SetFrame {
            id: f.table,
            frame: Rect::new(20.0, 10.0, 300.0, 300.0),
        },
    ]);
    f.clear_received();
    f
}

/// The middle of row `index`, as it shows.
fn middle(f: &Fixture, index: u32) -> (f32, f32) {
    let table = f.ui.table(f.table);
    (
        50.0,
        10.0 + (table.top_of(index) - table.offset()) as f32 + 12.0,
    )
}

fn activated(f: &Fixture) -> Vec<String> {
    f.model.borrow().activated.concat()
}

/// Astra round 2: down and up pairs with click counts 1 and 2.
#[test]
fn a_double_click_at_a_row_selects_then_activates_it() {
    let mut f = clickable(RowActivation::DoubleClick);
    let at = middle(&f, 2);
    click_at(&mut f, at, Modifiers::NONE, 1);
    assert_eq!(f.model.borrow().selection.ranges(), [range(2, 1)]);
    assert_eq!(activated(&f), [""; 0], "one click only selects");
    click_at(&mut f, at, Modifiers::NONE, 2);
    assert_eq!(activated(&f), ["C"]);
    click_at(&mut f, at, Modifiers::NONE, 3);
    assert_eq!(activated(&f), ["C"], "a third click does not again");
    // With a modifier a click only selects.
    let at = middle(&f, 4);
    click_at(&mut f, at, Modifiers::SHIFT, 2);
    assert_eq!(f.model.borrow().selection.ranges(), [range(2, 3)]);
    assert_eq!(activated(&f), ["C"]);
}

#[test]
fn with_single_click_activation_a_click_activates_and_the_second_does_not_again() {
    let mut f = clickable(RowActivation::SingleClick);
    let at = middle(&f, 3);
    click_at(&mut f, at, Modifiers::NONE, 1);
    assert_eq!(activated(&f), ["D"]);
    assert_eq!(f.model.borrow().selection.ranges(), [range(3, 1)]);
    click_at(&mut f, at, Modifiers::NONE, 2);
    assert_eq!(activated(&f), ["D"]);
    let at = middle(&f, 5);
    click_at(&mut f, at, Modifiers::PRIMARY, 1);
    assert_eq!(activated(&f), ["D"], "it only adds to the selection");
    assert_eq!(
        f.model.borrow().selection.ranges(),
        [range(3, 1), range(5, 1)]
    );
    // The helpers that name a row click the same way.
    f.ui.click_row(f.table, 6);
    f.ui.double_click_row(f.table, 7);
    assert_eq!(activated(&f), ["D", "G", "H"]);
}

#[test]
fn a_click_lands_on_the_row_that_shows_there() {
    // Scrolled: row 100 is at the top, half cut off.
    let mut f = Fixture::new(1000, 240.0, 5);
    f.ui.scroll_table_to_offset(f.table, 2412.0);
    click_at(&mut f, (50.0, 30.0), Modifiers::NONE, 1);
    assert_eq!(f.model.borrow().selection.ranges(), [range(101, 1)]);
    // A hosted label lets it through to the row, a hosted button does not.
    let label = f.host(102, 1, WidgetKind::Label, Vec::new(), IN_CELL);
    let button = f.host(104, 1, WidgetKind::Button, Vec::new(), IN_CELL);
    let at = |f: &Fixture, id| {
        let r = f.ui.absolute_frame(id);
        (r.x + 5.0, r.y + 5.0)
    };
    let (on_label, on_button) = (at(&f, label), at(&f, button));
    click_at(&mut f, on_label, Modifiers::NONE, 1);
    assert_eq!(f.model.borrow().selection.ranges(), [range(102, 1)]);
    let hit =
        f.ui.pointer_down(WINDOW, on_button.0, on_button.1, PointerButton::Primary);
    assert_eq!(hit, Some(button));
    f.ui.pointer_up(WINDOW, on_button.0, on_button.1, PointerButton::Primary);
    assert_eq!(f.model.borrow().selection.ranges(), [range(102, 1)]);
}

#[test]
fn a_press_that_is_no_click_of_a_row_does_nothing() {
    let mut f = clickable(RowActivation::SingleClick);
    let (c, d) = (middle(&f, 2), middle(&f, 3));
    // The press itself focuses the table: it has the focus already.
    f.ui.focus(f.table);
    f.clear_received();
    let press = |f: &mut Fixture, from: (f32, f32), to: (f32, f32), button| {
        f.ui.pointer_down(WINDOW, from.0, from.1, button);
        f.ui.pointer_up(WINDOW, to.0, to.1, button);
    };
    // Below the last row, released on another row or outside, or another
    // button.
    press(&mut f, (50.0, 270.0), (50.0, 270.0), PointerButton::Primary);
    press(&mut f, c, d, PointerButton::Primary);
    press(&mut f, c, (50.0, 400.0), PointerButton::Primary);
    press(&mut f, c, c, PointerButton::Secondary);
    assert_eq!(f.model.borrow().received, []);
    // The row under the pointer moved away before the release.
    f.ui.pointer_down(WINDOW, c.0, c.1, PointerButton::Primary);
    let edit = f.model.borrow_mut().move_rows(2, 1, 6);
    f.apply(vec![edit]);
    f.clear_received();
    f.ui.pointer_up(WINDOW, c.0, c.1, PointerButton::Primary);
    assert_eq!(f.model.borrow().received, []);
    // A disabled table.
    f.apply(vec![Mutation::SetProp {
        id: f.table,
        prop: Prop::Enabled(false),
    }]);
    f.clear_received();
    press(&mut f, d, d, PointerButton::Primary);
    f.ui.click_row(f.table, 1);
    f.ui.double_click_row(f.table, 1);
    assert_eq!(f.model.borrow().received, []);
}

/// Dragged to another row and back, a click is a click, as with a button.
#[test]
fn a_release_back_on_the_row_pressed_is_a_click() {
    let mut f = clickable(RowActivation::SingleClick);
    let (c, e) = (middle(&f, 2), middle(&f, 4));
    for (end, expected) in [(e, vec![]), (c, vec!["C"])] {
        f.clear_received();
        f.ui.pointer_down(WINDOW, c.0, c.1, PointerButton::Primary);
        f.ui.pointer_move(WINDOW, e.0, e.1);
        f.ui.pointer_move(WINDOW, end.0, end.1);
        f.ui.pointer_up(WINDOW, end.0, end.1, PointerButton::Primary);
        assert_eq!(activated(&f), expected);
    }
}

/// The handler of the click's selection edits the model or destroys the
/// table before the activation: by coordinates, as by name above.
#[test]
fn a_single_click_activates_the_row_the_user_saw() {
    let mut f = clickable(RowActivation::SingleClick);
    f.model.borrow_mut().hook = Some(Box::new(|m, e| {
        matches!(e, Event::RowSelectionChanged { .. }).then(|| vec![m.move_rows(2, 1, 6)])
    }));
    let at = middle(&f, 2);
    click_at(&mut f, at, Modifiers::NONE, 1);
    assert_eq!(activated(&f), ["C"]);
    let mut f = clickable(RowActivation::SingleClick);
    let t = f.table;
    f.model.borrow_mut().hook = Some(Box::new(move |_, e| {
        matches!(e, Event::RowSelectionChanged { .. }).then(|| vec![Mutation::Destroy { id: t }])
    }));
    click_at(&mut f, at, Modifiers::NONE, 1);
    assert!(!f.ui.has_table(t));
    assert_eq!(activated(&f), [""; 0]);
}

/// Runs `edit` at the first event `at` picks out.
fn once(
    f: &Fixture,
    at: fn(&Event) -> bool,
    edit: impl FnOnce(&mut Model) -> Vec<Mutation> + 'static,
) {
    let mut edit = Some(edit);
    f.model.borrow_mut().hook = Some(Box::new(move |m, e| {
        (at(e) && edit.is_some()).then(|| edit.take().expect("once")(m))
    }));
}

fn focuses(e: &Event) -> bool {
    matches!(e, Event::FocusChanged { focused: true, .. })
}

fn selects(e: &Event) -> bool {
    matches!(e, Event::RowSelectionChanged { .. })
}

/// Astra round 4: every way to click a row by its index, with an edit from
/// the focus's handler.
#[test]
fn a_click_is_of_the_row_there_before_the_table_is_focused() {
    type Click = fn(&mut Fixture);
    let clicks: [(RowActivation, Click); 3] = [
        (RowActivation::SingleClick, |f| f.ui.click_row(f.table, 9)),
        (RowActivation::SingleClick, |f| {
            f.ui.click_row_with(f.table, 9, Modifiers::NONE)
        }),
        (RowActivation::DoubleClick, |f| {
            f.ui.double_click_row(f.table, 9)
        }),
    ];
    for (activation, click) in clicks {
        let mut f = clickable(activation);
        assert_eq!(f.ui.table(f.table).count, 10);
        once(&f, focuses, |m| vec![m.remove(9, 1)]);
        click(&mut f);
        assert_eq!(activated(&f), [""; 0]);
        assert!(!f.model.borrow().received.iter().any(selects), "it ended");

        let mut f = clickable(activation);
        once(&f, focuses, |m| vec![m.replace(9, &["New"]), m.put([9])]);
        click(&mut f);
        assert_eq!(activated(&f), [""; 0]);
        assert!(!f.model.borrow().received.iter().any(selects), "it ended");

        let mut f = clickable(activation);
        once(&f, focuses, |m| vec![m.move_rows(9, 1, 1)]);
        click(&mut f);
        assert_eq!(activated(&f), ["J"]);
        assert_eq!(f.model.borrow().selection.ranges(), [range(1, 1)]);
    }
}

#[test]
#[should_panic(expected = "click on row 10 of 10")]
fn a_click_of_a_row_that_is_not_there_panics() {
    let mut f = clickable(RowActivation::DoubleClick);
    f.ui.double_click_row(f.table, 10);
}

/// The table holds the clicked row no longer, or never did: the edits say
/// where it is.
#[test]
fn a_click_follows_a_row_the_table_does_not_hold() {
    for (clicked, moved_to) in [(2, 900), (500, 700)] {
        for at in [focuses as fn(&Event) -> bool, selects] {
            let mut f = Fixture::new(1000, 240.0, 5);
            assert_eq!(f.held().contains(&clicked), clicked == 2);
            once(&f, at, move |m| vec![m.move_rows(clicked, 1, moved_to)]);
            f.ui.double_click_row(f.table, clicked);
            assert_eq!(activated(&f), [format!("row {clicked}")]);
        }
    }
    let mut f = Fixture::new(1000, 240.0, 5);
    once(&f, selects, |m| vec![m.replace(500, &["New"])]);
    f.ui.double_click_row(f.table, 500);
    assert_eq!(activated(&f), [""; 0]);
    // Another row put in its place with no edit is not the one clicked.
    let mut f = clickable(RowActivation::DoubleClick);
    once(&f, focuses, |m| {
        m.keys[2] = m.key("New");
        vec![m.put([2])]
    });
    f.ui.double_click_row(f.table, 2);
    assert_eq!(activated(&f), [""; 0]);
}

/// By coordinates: the press focuses the table, and the row it was on is
/// the one the release has to be on.
#[test]
fn a_press_is_of_the_row_there_before_the_table_is_focused() {
    let mut f = clickable(RowActivation::SingleClick);
    once(&f, focuses, |m| vec![m.replace(2, &["New"]), m.put([2])]);
    let at = middle(&f, 2);
    click_at(&mut f, at, Modifiers::NONE, 1);
    assert_eq!(activated(&f), [""; 0]);
    let mut f = clickable(RowActivation::SingleClick);
    once(&f, focuses, |m| vec![m.remove(9, 1)]);
    let at = middle(&f, 9);
    click_at(&mut f, at, Modifiers::NONE, 1);
    assert_eq!(activated(&f), [""; 0]);
}

/// Between the clicks of a double click by coordinates, the first one's
/// handler brings another row under the pointer.
#[test]
fn the_second_click_of_a_double_click_activates_only_the_row_of_the_first() {
    let edits: [fn(&mut Model) -> Vec<Mutation>; 3] = [
        |m| vec![m.remove(2, 1)],
        |m| vec![m.replace(2, &["New"]), m.put([2])],
        |m| vec![m.move_rows(2, 1, 6)],
    ];
    for edit in edits {
        let mut f = clickable(RowActivation::DoubleClick);
        once(&f, selects, edit);
        let at = middle(&f, 2);
        click_at(&mut f, at, Modifiers::NONE, 1);
        click_at(&mut f, at, Modifiers::NONE, 2);
        assert_eq!(activated(&f), [""; 0]);
        // A new double click there is of the row there now.
        click_at(&mut f, at, Modifiers::NONE, 1);
        click_at(&mut f, at, Modifiers::NONE, 2);
        assert_eq!(activated(&f).len(), 1);
    }
    // The click before the double click does not count: here the first of
    // the two is dragged off its row.
    let mut f = clickable(RowActivation::DoubleClick);
    let (c, e) = (middle(&f, 2), middle(&f, 4));
    click_at(&mut f, c, Modifiers::NONE, 1);
    f.ui.pointer_down(WINDOW, e.0, e.1, PointerButton::Primary);
    f.ui.pointer_up(WINDOW, c.0, c.1, PointerButton::Primary);
    click_at(&mut f, e, Modifiers::NONE, 2);
    assert_eq!(activated(&f), ["E"]);
}

/// Made outside the crate, as before the table stood on the shared model.
#[test]
fn a_headless_table_has_a_default() {
    let table = aluminium_core::headless::HeadlessTable::default();
    assert_eq!((table.count, table.revision, table.held()), (0, 0, 0));
    assert!(table.sent.is_empty());
}

#[test]
fn every_frame_drawn_waits_until_it_is_taken() {
    let mut f = clickable(RowActivation::DoubleClick);
    f.ui.take_presented(f.table);
    for i in 0..5000 {
        f.apply(vec![Mutation::SelectRows {
            id: f.table,
            ranges: vec![range(i % 10, 1)],
            lead: None,
        }]);
    }
    assert_eq!(f.ui.take_presented(f.table).len(), 5000);
    assert!(f.ui.take_presented(f.table).is_empty());
}

/// The first press is on the blank space below the rows, and rows come
/// under the pointer before the second: a row clicked once.
#[test]
fn a_press_on_blank_space_is_no_first_click_of_a_double_click() {
    let mut f = clickable(RowActivation::DoubleClick);
    let blank = (50.0, 270.0);
    // A row clicked before is forgotten by it too.
    for before in [None, Some(4)] {
        if let Some(row) = before {
            let at = middle(&f, row);
            click_at(&mut f, at, Modifiers::NONE, 1);
        }
        click_at(&mut f, blank, Modifiers::NONE, 1);
        let more = f.model.borrow_mut().insert_n(10, 1);
        f.apply(vec![more]);
        click_at(&mut f, blank, Modifiers::NONE, 2);
        assert_eq!(f.model.borrow().selection.ranges(), [range(10, 1)]);
        assert_eq!(activated(&f), [""; 0], "after {before:?}");
        let less = f.model.borrow_mut().remove(10, 1);
        f.apply(vec![less]);
    }
}

/// Astra round 2: the editor is not the cell's direct child.
#[test]
fn a_row_removed_with_a_nested_focused_editor_gives_the_focus_to_the_table() {
    for depth in [1, 2] {
        let mut f = pin_fixture();
        let row = f.model.borrow().id_at(3);
        let mut inside = f.host(3, 2, WidgetKind::Surface, Vec::new(), IN_CELL);
        for _ in 1..depth {
            inside = f.host_in(
                NativeParent::SurfaceContent(inside),
                row,
                WidgetKind::Surface,
                Vec::new(),
                IN_CELL,
            );
        }
        let field = f.host_in(
            NativeParent::SurfaceContent(inside),
            row,
            WidgetKind::TextInput,
            Vec::new(),
            Rect::new(1.0, 1.0, 40.0, 16.0),
        );
        // It is placed through what it is in, and moves with the row.
        let n = depth as f32;
        let (frame, inside) = f.ui.host_placement(field).unwrap();
        assert!(inside);
        assert_eq!((frame.x, frame.y), (101.0 + 2.0 * n, 73.0 + 2.0 * n));
        f.ui.focus(field);
        f.ui.compose_text(field, "か");
        scrolled_away(&mut f, 3, field, true);
        assert!(!f.ui.host_placement(field).unwrap().1);
        f.clear_received();
        let remove = f.model.borrow_mut().remove_with_hosts(3, 1);
        f.apply(remove);
        assert_eq!(f.ui.focused(), Some(f.table), "{depth} levels");
        let focused = Event::FocusChanged {
            id: f.table,
            focused: true,
        };
        assert!(f.model.borrow().received.contains(&focused));
        assert!(!f.heard(field), "silently for the field");
    }
}

/// Return after a click by coordinates, with no other word about focus
/// (Astra round 3).
#[test]
fn a_press_on_a_row_focuses_the_table_so_return_activates_it() {
    let mut f = clickable(RowActivation::DoubleClick);
    f.apply(vec![Mutation::SetProp {
        id: f.table,
        prop: Prop::TableActivates(true),
    }]);
    let at = middle(&f, 2);
    f.ui.pointer_down(WINDOW, at.0, at.1, PointerButton::Primary);
    assert_eq!(f.ui.focused(), Some(f.table), "at the press, as in a list");
    f.ui.pointer_up(WINDOW, at.0, at.1, PointerButton::Primary);
    let focused = Event::FocusChanged {
        id: f.table,
        focused: true,
    };
    assert_eq!(f.model.borrow().received[0], focused, "before it selects");
    f.ui.press_key(WINDOW, Key::Enter, Modifiers::NONE);
    assert_eq!(activated(&f), ["C"]);

    // A Control-click on macOS is the context menu's, as in a list.
    if Modifiers::PRIMARY != Modifiers::CONTROL {
        f.ui.blur();
        f.clear_received();
        click_at(&mut f, at, Modifiers::CONTROL, 1);
        assert_eq!(f.model.borrow().received, []);
    }

    // By the row's name too.
    f.ui.blur();
    f.ui.click_row(f.table, 3);
    f.ui.press_key(WINDOW, Key::Enter, Modifiers::NONE);
    assert_eq!(activated(&f), ["C", "D"]);

    // Neither a right click nor a disabled table takes it.
    f.ui.blur();
    f.ui.pointer_down(WINDOW, at.0, at.1, PointerButton::Secondary);
    f.ui.pointer_up(WINDOW, at.0, at.1, PointerButton::Secondary);
    assert_eq!(f.ui.focused(), None);
    f.apply(vec![Mutation::SetProp {
        id: f.table,
        prop: Prop::Enabled(false),
    }]);
    click_at(&mut f, at, Modifiers::NONE, 1);
    assert_eq!(f.ui.focused(), None);
    f.ui.press_key(WINDOW, Key::Enter, Modifiers::NONE);
    assert_eq!(activated(&f), ["C", "D"]);
}

#[test]
fn a_press_on_a_hosted_field_leaves_the_focus_with_it() {
    let mut f = pin_fixture();
    let field = f.host(3, 2, WidgetKind::TextInput, Vec::new(), IN_CELL);
    let row = middle_of(&f, 3);
    let r = f.ui.absolute_frame(field);
    let at = (r.x + 5.0, r.y + 5.0);
    let press = |f: &mut Fixture, at: (f32, f32)| {
        f.ui.pointer_down(WINDOW, at.0, at.1, PointerButton::Primary);
        f.ui.pointer_up(WINDOW, at.0, at.1, PointerButton::Primary);
    };
    press(&mut f, row);
    assert_eq!(f.ui.focused(), Some(f.table));
    press(&mut f, at);
    assert_eq!(f.ui.focused(), Some(field), "from the table");
    press(&mut f, at);
    assert_eq!(f.ui.focused(), Some(field), "and it stays");
    // The row beside the field takes it back.
    press(&mut f, row);
    assert_eq!(f.ui.focused(), Some(f.table));
}

/// The middle of row `index`'s first column, in a table at the corner.
fn middle_of(f: &Fixture, index: u32) -> (f32, f32) {
    let table = f.ui.table(f.table);
    (50.0, (table.top_of(index) - table.offset()) as f32 + 12.0)
}

/// The press and the release must hit the same thing (Astra round 3).
#[test]
fn a_release_over_a_control_in_the_row_is_no_click_of_the_row() {
    let mut f = Fixture::empty(3, 5);
    let first = f.model.borrow_mut().insert_n(0, 20);
    f.mount(first, 240.0);
    let mut model = table_model(3);
    model.activation = RowActivation::SingleClick;
    f.apply(vec![Mutation::SetProp {
        id: f.table,
        prop: Prop::TableModel(Box::new(model)),
    }]);
    let button = f.host(3, 2, WidgetKind::Button, Vec::new(), IN_CELL);
    let (row, r) = (middle_of(&f, 3), f.ui.absolute_frame(button));
    let on_button = (r.x + 5.0, r.y + 5.0);
    for (from, to) in [(row, on_button), (on_button, row)] {
        f.ui.pointer_down(WINDOW, from.0, from.1, PointerButton::Primary);
        f.ui.pointer_up(WINDOW, to.0, to.1, PointerButton::Primary);
        // Nor does a later release complete it.
        f.ui.pointer_up(WINDOW, row.0, row.1, PointerButton::Primary);
        assert_eq!(f.model.borrow().selection.ranges(), []);
        assert_eq!(activated(&f), [""; 0]);
    }
}

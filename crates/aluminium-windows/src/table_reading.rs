//! What assistive technology reads of a drawn table on Windows, and what it may do
//! with it (`WAVE6.md` §3.6): the rules that do not depend on who draws the table.
//!
//! As `table_rules`, for the backends that draw a table themselves, and plain data.

use std::sync::atomic::{AtomicU64, Ordering};

use aluminium_core::protocol::{
    ColumnId, Event, Modifiers, RowId, RowQuery, RowRef, TableSelection, TableSemantics, WidgetId,
};
use aluminium_core::rows::TableState;

/// The `LocateRow` request numbers of this process.
static NEXT_REQUEST: AtomicU64 = AtomicU64::new(1);
/// How many selected rows are listed at most.
const SELECTION_LIMIT: usize = 4096;
/// `UIA_ScrollPatternNoScroll`.
pub const NO_SCROLL: f64 = -1.0;

/// A row, by its id once known, else by its index.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct RowKey {
    pub index: u32,
    pub id: Option<RowId>,
}

impl RowKey {
    /// The row at `index` now.
    pub fn at(table: &TableState, index: u32) -> Option<Self> {
        (index < table.count).then(|| RowKey {
            index,
            id: table.row(index).map(|row| row.id),
        })
    }

    /// Where the row is now.
    pub fn index_in(self, table: &TableState) -> Option<u32> {
        let at_index = (self.index < table.count).then_some(self.index);
        match self.id {
            // A row the table holds is where it is now; one it does not
            // (a located row, not yet realized) is where it was found,
            // unless another row is held there.
            Some(row) => table
                .index_of(row)
                .or(at_index.filter(|&i| table.row(i).is_none())),
            None => at_index,
        }
    }
}

/// One row as assistive technology reads it.
#[derive(Clone, PartialEq, Debug)]
pub struct RowRead {
    pub index: u32,
    /// Its label, or what its first cell says.
    pub name: String,
    pub help: String,
    pub identifier: String,
    pub enabled: bool,
    pub selected: bool,
    pub in_view: bool,
    /// How many rows there are.
    pub count: u32,
    /// The cells' texts, in column order.
    pub cells: Vec<String>,
}

impl RowRead {
    pub fn of(table: &TableState, index: u32) -> Self {
        let row = table.row(index);
        let cells: Vec<String> = row
            .map(|r| r.cells.iter().map(|c| c.text.clone()).collect())
            .unwrap_or_default();
        let name = row
            .map(|r| {
                if r.label.is_empty() {
                    cells.first().cloned().unwrap_or_default()
                } else {
                    r.label.clone()
                }
            })
            .unwrap_or_default();
        Self {
            index,
            name,
            help: row.map(|r| r.help.clone()).unwrap_or_default(),
            identifier: row.map(|r| r.identifier.clone()).unwrap_or_default(),
            enabled: row.is_none_or(|r| r.enabled),
            selected: table.is_selected(index),
            in_view: table.rows_in_view().contains(&index),
            count: table.count,
            cells,
        }
    }
}

/// Whether it is a table of rows and columns, not a list.
pub fn is_grid(table: &TableState) -> bool {
    let model = table.model.as_ref();
    model.is_some_and(|model| model.semantics == TableSemantics::Table)
}

pub fn columns(table: &TableState) -> u32 {
    table.model.as_ref().map_or(0, |m| m.columns.len() as u32)
}

/// The title of `column`, and whether the rows can be in its order: then it is pressed
/// for that, as by a click.
pub fn title(table: &TableState, column: ColumnId) -> Option<(String, bool)> {
    let at = table.column_at(column)?;
    let column = table.model.as_ref()?.columns.get(at)?;
    Some((column.title.clone(), column.sortable))
}

pub fn is_multiple(table: &TableState) -> bool {
    table.selects() == TableSelection::Multiple
}

/// The rows that are selected, the first `SELECTION_LIMIT` of them.
pub fn selected(table: &TableState) -> Vec<RowKey> {
    let rows = table.selection.iter();
    rows.flat_map(|r| r.first..r.first + r.count)
        .take(SELECTION_LIMIT)
        .filter_map(|row| RowKey::at(table, row))
        .collect()
}

/// Whether a row that is `selected` has to change to be as `wanted`, beside the others
/// that are. `None`: that cannot be, as only one row can be selected.
pub fn changes(selected: bool, wanted: bool, multiple: bool) -> Option<bool> {
    match selected == wanted {
        true => Some(false),
        false => multiple.then_some(true),
    }
}

/// Row `key` where it is now, and the revision of that, if it is there and enabled:
/// what a press of it tells the core.
pub fn pressable(table: &TableState, key: RowKey) -> Option<(u64, RowRef)> {
    let index = key.index_in(table)?;
    let enabled = table.row(index).is_none_or(|row| row.enabled);
    enabled.then(|| (table.revision, RowRef::new(index, key.id)))
}

/// The keyboard goes to row `index`. What is selected stays, where that can be more than
/// one row: a client gives a row the focus before it adds it to the others.
pub fn lead_to(table: &mut TableState, id: WidgetId, index: u32) -> Event {
    if table.selects() == TableSelection::Single {
        return table.click_selection(id, index, Modifiers::NONE);
    }
    let selection = table.selection.clone();
    table.native_selection(id, selection, Some(index), true)
}

/// How far a table goes at once.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Amount {
    PageBack,
    LineBack,
    Nothing,
    Line,
    Page,
}

impl Amount {
    fn of(self, line: f64, page: f64) -> f64 {
        match self {
            Amount::PageBack => -page,
            Amount::LineBack => -line,
            Amount::Nothing => 0.0,
            Amount::Line => line,
            Amount::Page => page,
        }
    }
}

/// Where the table is after it went `across` and `down`: how far from the left and
/// from the top. `None`: it does not go that way.
pub fn stepped(table: &TableState, across: Amount, down: Amount) -> (Option<f64>, Option<f64>) {
    let line = f64::from(table.estimate());
    let (width, height) = table.viewport();
    let (x, y) = (across.of(line, width), down.of(line, height));
    (
        (x != 0.0).then(|| table.sideways() + x),
        (y != 0.0).then(|| table.offset() + y),
    )
}

/// The same for these parts of the whole way, in percent, or [`NO_SCROLL`].
pub fn at_percent(table: &TableState, across: f64, down: f64) -> (Option<f64>, Option<f64>) {
    let to = |max: f64, percent: f64| {
        (percent != NO_SCROLL).then(|| max * percent.clamp(0.0, 100.0) / 100.0)
    };
    (
        to(table.max_sideways(), across),
        to(table.max_offset(), down),
    )
}

/// How far it is, across and down, in percent of the whole way, or [`NO_SCROLL`].
pub fn percent(table: &TableState) -> (f64, f64) {
    let part = |at: f64, max: f64| match max > 0.0 {
        true => at / max * 100.0,
        false => NO_SCROLL,
    };
    (
        part(table.sideways(), table.max_sideways()),
        part(table.offset(), table.max_offset()),
    )
}

/// How much of it shows, across and down, in percent.
pub fn view_size(table: &TableState) -> (f64, f64) {
    let part = |view: f64, total: f64| match total > 0.0 {
        true => (view / total * 100.0).min(100.0),
        false => 100.0,
    };
    let (width, height) = table.viewport();
    (
        part(width, table.columns_width()),
        part(height, table.content_height()),
    )
}

/// What a client looks for.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Sought {
    Name(String),
    Identifier(String),
}

/// Have the next row step look for the first such row after row `after`. The number
/// that `TableState::located` has the answer under.
pub fn seek(table: &mut TableState, sought: Sought, after: Option<RowId>) -> u64 {
    let request = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed);
    table.locate(
        request,
        match sought {
            Sought::Name(text) => RowQuery::Name { text, after },
            Sought::Identifier(text) => RowQuery::Identifier { text, after },
        },
    );
    request
}

/// What [`seek`] found.
pub fn found(table: &TableState, request: u64) -> Option<RowKey> {
    let (_, row) = table.located(request)?;
    row.map(|row| RowKey {
        index: row.index,
        id: row.id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table_rules::apply;
    use aluminium_core::protocol::{
        AnchorRule, ColumnId, Mutation, RowEdit, RowRange, RowRef, TableCell, TableColumnSpec,
        TableModel, TableRow,
    };
    use aluminium_core::rows::TablePolicy;

    const ID: WidgetId = WidgetId(7);

    /// Ten rows, 20 high, of which the first two are held, in a view of 5; two columns,
    /// together twice as wide as it.
    fn table() -> TableState {
        let mut t = TableState::new(TablePolicy::WIN32);
        let column = |n| TableColumnSpec::new(ColumnId(n), "Name", 100.0);
        let mut model = TableModel::new(vec![column(1), column(2)], 20.0);
        model.selection = TableSelection::Multiple;
        t.set_model(ID, model);
        t.set_viewport(100.0, 100.0);
        edit(&mut t, 1, 0, 10);
        let row = |i: u32| {
            let cells = [format!("row {i}"), format!("{i} kB")].map(TableCell::text);
            TableRow::new(RowId(u64::from(i) + 100), i, 20.0, cells.into())
        };
        t.put(ID, vec![row(0), row(1)]);
        t
    }

    #[test]
    fn a_row_with_the_keyboard_does_not_cost_the_others_their_selection() {
        let mut t = table();
        t.click_selection(ID, 1, Modifiers::NONE);
        let told = lead_to(&mut t, ID, 4);
        let Event::RowSelectionChanged { ranges, lead, .. } = told else {
            panic!("{told:?}");
        };
        assert_eq!(lead.map(|row| row.index), Some(4));
        assert_eq!((ranges[0].first, ranges[0].count, ranges.len()), (1, 1, 1));
        t.click_selection(ID, 4, Modifiers::CONTROL);
        let all: Vec<_> = selected(&t).iter().map(|row| row.index).collect();
        assert_eq!(all, [1, 4]);
        // Where only one can be selected, it goes with the keyboard.
        let mut model = t.model.clone().unwrap();
        model.selection = TableSelection::Single;
        t.set_model(ID, model);
        lead_to(&mut t, ID, 2);
        assert_eq!(selected(&t)[0].index, 2);
    }

    fn edit(t: &mut TableState, revision: u64, at: u32, inserted: u32) {
        let edit = RowEdit::Splice {
            at,
            removed: 0,
            inserted,
        };
        let anchor = AnchorRule::KeepTop;
        let id = ID;
        apply(
            t,
            &Mutation::EditRows {
                id,
                revision,
                edit,
                anchor,
            },
        );
    }

    #[test]
    fn a_key_goes_with_its_row() {
        let mut t = table();
        let held = RowKey::at(&t, 1).unwrap();
        let other = RowKey::at(&t, 5).unwrap();
        assert_eq!((held.id, other.id), (Some(RowId(101)), None));
        assert_eq!(RowKey::at(&t, 10), None);
        edit(&mut t, 2, 0, 3);
        assert_eq!(held.index_in(&t), Some(4));
        let pressed = Some((2, RowRef::new(4, held.id)));
        assert_eq!(pressable(&t, held), pressed);
        assert_eq!(title(&t, ColumnId(u32::MAX)), None);
        // Nobody knows yet which row that was.
        assert_eq!(other.index_in(&t), Some(5));
        // One that was found, and another one is in its place.
        let found = |index| RowKey {
            index,
            id: Some(RowId(900)),
        };
        assert_eq!(found(8).index_in(&t), Some(8));
        assert_eq!(found(4).index_in(&t), None);
        assert_eq!(pressable(&t, found(4)), None);
        assert_eq!(found(13).index_in(&t), None);
    }

    #[test]
    fn a_row_is_called_by_its_label_or_its_first_cell() {
        let mut t = table();
        let read = RowRead::of(&t, 1);
        assert_eq!((&*read.name, read.count, read.in_view), ("row 1", 10, true));
        assert_eq!(read.cells, ["row 1", "1 kB"]);
        let mut row = t.row(1).unwrap().clone();
        row.label = "The second".into();
        t.put(ID, vec![row]);
        assert_eq!(RowRead::of(&t, 1).name, "The second");
        // One that is not held has nothing to say yet, and can be worked with.
        let read = RowRead::of(&t, 7);
        assert_eq!((&*read.name, read.enabled, read.in_view), ("", true, false));
    }

    #[test]
    fn it_scrolls_by_steps_and_by_parts_of_the_way() {
        let mut t = table();
        assert_eq!(percent(&t), (0.0, 0.0));
        assert_eq!(view_size(&t), (50.0, 50.0));
        assert_eq!(
            stepped(&t, Amount::Nothing, Amount::Line),
            (None, Some(20.0))
        );
        assert_eq!(
            stepped(&t, Amount::PageBack, Amount::Page),
            (Some(-100.0), Some(100.0))
        );
        assert_eq!(at_percent(&t, NO_SCROLL, 50.0), (None, Some(50.0)));
        assert_eq!(at_percent(&t, 300.0, NO_SCROLL), (Some(100.0), None));
        t.scroll_to_offset(25.0);
        assert_eq!(percent(&t), (0.0, 25.0));
        t.set_viewport(500.0, 500.0);
        assert_eq!(percent(&t), (NO_SCROLL, NO_SCROLL));
        assert_eq!(view_size(&t), (100.0, 100.0));
    }

    #[test]
    fn the_selection_is_listed_up_to_a_limit() {
        let mut t = table();
        let ranges = [(0, 1), (4, 2)].map(|(first, count)| RowRange::new(first, count).unwrap());
        t.select(ID, ranges.into(), Some(4));
        let rows: Vec<_> = selected(&t).iter().map(|row| row.index).collect();
        assert_eq!(rows, [0, 4, 5]);
        edit(&mut t, 2, 10, 9_990);
        t.select(ID, vec![RowRange::new(0, 10_000).unwrap()], Some(0));
        assert_eq!(selected(&t).len(), SELECTION_LIMIT);
        assert_eq!(changes(true, true, false), Some(false));
        assert_eq!(changes(false, true, true), Some(true));
        assert_eq!(changes(false, true, false), None);
    }

    #[test]
    fn each_search_has_an_answer_of_its_own() {
        let mut t = table();
        let first = seek(&mut t, Sought::Name("row 5".into()), None);
        let second = seek(&mut t, Sought::Identifier("five".into()), Some(RowId(100)));
        assert_ne!(first, second);
        assert_eq!(found(&t, second), None);
        t.set_located(second, 1, Some(RowRef::new(5, Some(RowId(105)))));
        let key = RowKey {
            index: 5,
            id: Some(RowId(105)),
        };
        assert_eq!(found(&t, second), Some(key));
        t.set_located(second + 1, 1, None);
        assert_eq!(found(&t, second + 1), None);
    }
}

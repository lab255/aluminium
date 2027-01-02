//! What every drawn table on Windows does alike: the row step, what the core
//! tells of the rows, which look a row has, and the sizes and colours that
//! come from the theme beside the `TableLook`.
//!
//! For the backends that draw a table themselves; not for apps. Plain data, so
//! it is compiled and tested on every host.

use aluminium_core::protocol::{
    ColorValue, ColumnId, Event, Mutation, RowLook, RowSeparators, TableLook, WidgetId,
};
use aluminium_core::rows::{TableState, ROW_STEP_ROUNDS};
use aluminium_core::theme::{
    focused_row, row_inset, table_header_height, ColorToken, ControlState, FocusRow, Space,
    TextRole, ThemeSnapshot,
};

/// The size of the mark at the header of the sorted column, points.
pub const SORT_MARK: f32 = 12.0;

/// How near a column's edge, in points, the header's pointer resizes it.
const EDGE: f32 = 4.0;

/// What a table's look takes from its theme.
#[derive(Clone, PartialEq, Debug)]
pub struct Measures {
    /// The header's height, points; 0 without a header.
    pub header: f32,
    /// A cell's horizontal padding, points.
    pub pad: f32,
    /// Between an icon, a text and what is hosted after it, points.
    pub gap: f32,
    /// An icon's side, points.
    pub icon: f32,
    /// The selection indicator: width, height and radius, points.
    pub indicator: Option<(f32, f32, f32)>,
    /// Its colours for a selection with the focus, and without it.
    pub indicator_selected: Option<ColorValue>,
    pub indicator_unfocused: Option<ColorValue>,
    /// The header's washes and its sorted title's colour.
    pub header_hover: Option<ColorValue>,
    pub header_pressed: Option<ColorValue>,
    pub header_sorted: Option<ColorValue>,
}

impl Measures {
    pub fn of(theme: &ThemeSnapshot, header: bool, sidebar: bool) -> Self {
        let th = theme.theme();
        let body = theme.type_style(TextRole::Body);
        // The core's height for every backend's header, which the reference
        // takes from the rows' viewport too.
        let header_pt = if header {
            table_header_height(th, &body)
        } else {
            0.0
        };
        let marker = th.components.row_indicator;
        let indicator = {
            let rest = marker.rest;
            rest.width.map(|w| w.resolve(th)).map(|w| {
                let h = rest.height.map_or(w, |h| h.resolve(th));
                (w, h, rest.radius.map_or(0.0, |r| r.resolve(th)))
            })
        };
        let high = theme.high_contrast();
        let mark = |state: ControlState| {
            // A sidebar's selection keeps its indicator without the focus.
            let state = match (sidebar, state) {
                (true, ControlState::Pressed) => ControlState::Selected,
                _ => state,
            };
            marker.resolve(state).background.map(|c| {
                if high {
                    theme.resolve(ColorToken::SelectedLabel)
                } else {
                    theme.resolve(c)
                }
            })
        };
        let header_style = th.components.table_header;
        Self {
            header: header_pt,
            pad: row_inset(th, sidebar),
            gap: th.space(Space::Control),
            icon: th.layout.row_icon_size,
            indicator,
            indicator_selected: mark(ControlState::Selected),
            indicator_unfocused: mark(ControlState::Pressed),
            header_hover: header_style.hover.background.map(|c| theme.resolve(c)),
            header_pressed: header_style.pressed.background.map(|c| theme.resolve(c)),
            header_sorted: header_style.selected.foreground.map(|c| theme.resolve(c)),
        }
    }
}

/// How a row looks now.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum RowState {
    Rest,
    /// Every other row, where the model asks for that.
    Alternate,
    /// Under the pointer, or pressed.
    Hovered,
    Selected,
    /// Selected, in a table without the focus.
    Unfocused,
    Disabled,
}

impl RowState {
    /// Of row `index` of `table`, which has the focus or not and where the
    /// user presses row `pressed`.
    pub fn of(
        table: &TableState,
        index: u32,
        enabled: bool,
        focused: bool,
        pressed: Option<u32>,
    ) -> Self {
        let alternating = table
            .model
            .as_ref()
            .is_some_and(|m| m.separators == RowSeparators::Alternating);
        if !enabled {
            Self::Disabled
        } else if table.is_selected(index) {
            if focused {
                Self::Selected
            } else {
                Self::Unfocused
            }
        } else if table.hovered == Some(index) || pressed == Some(index) {
            Self::Hovered
        } else if alternating && index % 2 == 1 {
            Self::Alternate
        } else {
            Self::Rest
        }
    }

    pub fn is_selected(self) -> bool {
        matches!(self, Self::Selected | Self::Unfocused)
    }

    /// Its colours in `look`.
    pub fn colors(self, look: &TableLook) -> &RowLook {
        match self {
            Self::Rest => &look.row,
            Self::Alternate => &look.alternate,
            Self::Hovered => &look.hovered,
            Self::Selected => &look.selected,
            Self::Unfocused => &look.selected_unfocused,
            Self::Disabled => &look.disabled,
        }
    }
}

/// The row that shows the focus ring of a table with the focus, at `scale` pixels
/// for a point. `None`: the ring is round the table, as there is no such row, or
/// not all of it is in view. The table knows which row the keyboard moves from,
/// so unlike a composed list's it need not be the only one selected.
pub fn ring_row(table: &TableState, scale: f64) -> Option<u32> {
    let row = table.lead.filter(|i| *i < table.count).map(|index| {
        let top = ((table.top_of(index) - table.offset()) * scale).round();
        let bottom = top + (f64::from(table.height_of(index)) * scale).round();
        FocusRow {
            row: index,
            selected: true,
            enabled: table.row(index).is_none_or(|r| r.enabled),
            whole: top >= 0.0 && bottom <= (table.viewport().1 * scale).round(),
        }
    });
    focused_row(row)
}

/// The column whose header is at `x` of the view, in points, and whether `x` is on
/// its trailing edge (a resizable column's).
pub fn header_at(table: &TableState, x: f64) -> Option<(usize, bool)> {
    let model = table.model.as_ref()?;
    let x = x + table.sideways();
    let mut left = 0.0;
    for (i, c) in model.columns.iter().enumerate() {
        let right = left + f64::from(table.width_of(i));
        if (right - x).abs() <= f64::from(EDGE) && c.resizable {
            return Some((i, true));
        }
        if x >= left && x < right {
            return Some((i, false));
        }
        left = right;
    }
    None
}

/// A column being resized from the header, as it was before.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Resize {
    pub column: ColumnId,
    width: f32,
    min: f32,
    max: Option<f32>,
}

impl Resize {
    /// Of column `index`.
    pub fn of(table: &TableState, index: usize) -> Option<Self> {
        let c = table.model.as_ref()?.columns.get(index)?;
        Some(Self {
            column: c.id,
            width: table.width_of(index),
            min: c.min,
            max: c.max,
        })
    }

    /// Its width when its edge has gone `by` points.
    pub fn by(&self, by: f32) -> f32 {
        let width = (self.width + by).max(self.min);
        self.max.map_or(width, |max| width.min(max))
    }
}

/// The table that `mutation` is about, if it is one about a table's rows.
pub fn table_of(mutation: &Mutation) -> Option<WidgetId> {
    match mutation {
        Mutation::EditRows { id, .. }
        | Mutation::PutRows { id, .. }
        | Mutation::ReleaseRows { id, .. }
        | Mutation::ForgetRowHeights { id }
        | Mutation::SelectRows { id, .. }
        | Mutation::ScrollToRow { id, .. }
        | Mutation::RowLocated { id, .. } => Some(*id),
        _ => None,
    }
}

/// Do in `table` what the core tells of its rows.
pub fn apply(table: &mut TableState, mutation: &Mutation) {
    let Some(id) = table_of(mutation) else {
        return;
    };
    match mutation {
        Mutation::EditRows {
            revision,
            edit,
            anchor,
            ..
        } => {
            // Rows that end take their providers' identity with them;
            // a provider's next call finds its row by id or fails.
            let _ = table.edit(id, *revision, edit.clone(), *anchor);
        }
        Mutation::PutRows { rows, .. } => table.put(id, rows.clone()),
        Mutation::ReleaseRows { rows, .. } => table.release(rows),
        Mutation::ForgetRowHeights { .. } => table.forget_heights(),
        Mutation::SelectRows { ranges, lead, .. } => table.select(id, ranges.clone(), *lead),
        Mutation::ScrollToRow { index, align, .. } => table.scroll_to_row(id, *index, *align),
        Mutation::RowLocated {
            request,
            revision,
            row,
            ..
        } => table.set_located(*request, *revision, *row),
        _ => {}
    }
    table.dirty = true;
}

/// The tables of a session, for [`row_step`].
pub trait Steps {
    fn tables(&self) -> Vec<WidgetId>;
    /// Run `f` on table `id`, with nothing else of the session borrowed.
    /// `None`: it is gone, or in use.
    fn with<R>(&self, id: WidgetId, f: impl FnOnce(&mut TableState) -> R) -> Option<R>;
    /// Table `id` asks the core for something: its frame has begun.
    fn asks(&self, _id: WidgetId) {}
    /// Tell the core `event` and apply its whole answer. `false`: the session
    /// ends.
    fn tell(&self, event: Event) -> bool;
    fn is_ending(&self) -> bool;
}

/// The outer dispatcher (`WAVE6.md` §2.1): for each table with pending
/// work, up to [`ROW_STEP_ROUNDS`] rounds of one request at a time, each
/// reply applied whole before the table is looked up again. Only while no
/// batch is being applied and no borrow is held, and never in itself: a
/// request made while it runs waits for the next run. What shows follows from
/// the tables' state after it.
pub fn row_step(session: &impl Steps) {
    for _ in 0..ROW_STEP_ROUNDS {
        let mut sent_in_round = false;
        let mut ids = session.tables();
        ids.sort();
        for id in &ids {
            let _ = session.with(*id, TableState::begin_round);
        }
        for id in ids {
            let mut sent_visible = false;
            loop {
                if session.is_ending() {
                    break;
                }
                // Looked up again after each reply: it may have destroyed
                // the table (its pending work goes with it).
                let request = session.with(id, |t| {
                    let request = t.next_request(id, &mut sent_visible);
                    t.sent += u64::from(request.is_some());
                    request
                });
                let Some(request) = request.flatten() else {
                    break;
                };
                session.asks(id);
                sent_in_round = true;
                if !session.tell(request) {
                    break;
                }
                let _ = session.with(id, TableState::refresh);
            }
        }
        if !sent_in_round {
            break;
        }
    }
    for id in session.tables() {
        let _ = session.with(id, TableState::end_step);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aluminium_core::protocol::{
        AnchorRule, ColumnId, RowEdit, RowId, RowRange, TableCell, TableColumnSpec, TableModel,
        TableRow,
    };
    use aluminium_core::rows::TablePolicy;
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;

    const ID: WidgetId = WidgetId(7);

    fn table(rows: u32) -> TableState {
        let mut t = TableState::new(TablePolicy::WIN32);
        let column = TableColumnSpec::new(ColumnId(1), "Name", 0.0);
        t.set_model(ID, TableModel::new(vec![column], 20.0));
        t.set_viewport(200.0, 100.0);
        let edit = RowEdit::Splice {
            at: 0,
            removed: 0,
            inserted: rows,
        };
        apply(&mut t, &edited(1, edit));
        t
    }

    fn edited(revision: u64, edit: RowEdit) -> Mutation {
        Mutation::EditRows {
            id: ID,
            revision,
            edit,
            anchor: AnchorRule::KeepTop,
        }
    }

    fn put(range: RowRange, height: f32) -> Mutation {
        let row = |i: u32| {
            let cells = vec![TableCell::text(format!("row {i}"))];
            TableRow::new(RowId(u64::from(i) + 100), i, height, cells)
        };
        Mutation::PutRows {
            id: ID,
            rows: (range.first..range.first + range.count).map(row).collect(),
        }
    }

    /// Two columns of 100 and 60, of which the second has its width for good.
    fn two_columns() -> TableState {
        let mut t = table(4);
        let mut first = TableColumnSpec::new(ColumnId(1), "Name", 100.0);
        (first.min, first.max) = (40.0, Some(150.0));
        let mut second = TableColumnSpec::new(ColumnId(2), "Size", 60.0);
        second.resizable = false;
        t.set_model(ID, TableModel::new(vec![first, second], 20.0));
        t
    }

    #[test]
    fn a_header_has_an_edge_on_both_sides_of_it() {
        let mut t = two_columns();
        let hits = [0.0, 95.9, 96.0, 104.0, 104.1, 159.0, 161.0].map(|x| header_at(&t, x));
        let (first, second) = (Some((0, false)), Some((1, false)));
        let edge = Some((0, true));
        assert_eq!(hits, [first, first, edge, edge, second, second, None]);
        t.set_viewport(80.0, 100.0);
        t.scroll_sideways_to(50.0);
        assert_eq!(header_at(&t, 50.0), edge);
    }

    #[test]
    fn a_column_is_resized_within_its_bounds() {
        let of = Resize::of(&two_columns(), 0).unwrap();
        assert_eq!(of.column, ColumnId(1));
        assert_eq!([-80.0, 7.5, 80.0].map(|by| of.by(by)), [40.0, 107.5, 150.0]);
    }

    #[test]
    fn a_row_has_one_look() {
        let mut t = table(4);
        let of = |t: &TableState, i, enabled, focused, pressed| {
            RowState::of(t, i, enabled, focused, pressed)
        };
        assert_eq!(of(&t, 1, true, true, None), RowState::Rest);
        t.model.as_mut().unwrap().separators = RowSeparators::Alternating;
        assert_eq!(of(&t, 1, true, true, None), RowState::Alternate);
        assert_eq!(of(&t, 2, true, true, None), RowState::Rest);
        assert_eq!(of(&t, 1, true, true, Some(1)), RowState::Hovered);
        t.hovered = Some(1);
        assert_eq!(of(&t, 1, true, true, None), RowState::Hovered);
        t.select(ID, vec![RowRange::new(1, 1).unwrap()], Some(1));
        assert_eq!(of(&t, 1, true, true, Some(1)), RowState::Selected);
        assert_eq!(of(&t, 1, true, false, None), RowState::Unfocused);
        assert_eq!(of(&t, 1, false, true, Some(1)), RowState::Disabled);
    }

    #[test]
    fn the_ring_is_round_the_lead_row_or_the_table() {
        let mut t = table(40);
        let range = RowRange::new(0, 8).unwrap();
        apply(&mut t, &put(range, 20.0));
        assert_eq!(ring_row(&t, 1.5), None);
        t.select(ID, vec![range], Some(4));
        assert_eq!(ring_row(&t, 1.5), Some(4));
        // The viewport has five rows.
        t.select(ID, vec![range], Some(5));
        assert_eq!(ring_row(&t, 1.5), None);
        t.scroll_to_offset(10.0);
        assert_eq!(ring_row(&t, 1.0), None);
        t.scroll_to_offset(20.0);
        assert_eq!(ring_row(&t, 1.0), Some(5));
    }

    /// A session of one table, whose core answers with rows of `height`.
    struct Session {
        tables: RefCell<HashMap<WidgetId, TableState>>,
        height: f32,
        told: RefCell<Vec<Event>>,
        ends: Cell<bool>,
        destroys: bool,
    }

    impl Steps for Session {
        fn tables(&self) -> Vec<WidgetId> {
            self.tables.borrow().keys().copied().collect()
        }
        fn with<R>(&self, id: WidgetId, f: impl FnOnce(&mut TableState) -> R) -> Option<R> {
            self.tables.borrow_mut().get_mut(&id).map(f)
        }
        fn tell(&self, event: Event) -> bool {
            self.told.borrow_mut().push(event.clone());
            if self.destroys {
                self.tables.borrow_mut().clear();
            }
            if let Event::RowsVisible { rows, .. } = event {
                let _ = self.with(ID, |t| apply(t, &put(rows, self.height)));
            }
            !self.ends.get()
        }
        fn is_ending(&self) -> bool {
            self.ends.get()
        }
    }

    fn session(height: f32) -> Session {
        Session {
            tables: RefCell::new(HashMap::from([(ID, table(1000))])),
            height,
            told: RefCell::default(),
            ends: Cell::new(false),
            destroys: false,
        }
    }

    #[test]
    fn a_step_asks_until_the_rows_in_view_are_there() {
        // As tall as the estimate: one question.
        let s = session(20.0);
        row_step(&s);
        assert_eq!(s.told.borrow().len(), 1);
        assert_eq!(s.with(ID, |t| t.held()), Some(5));
        row_step(&s);
        assert_eq!(s.told.borrow().len(), 1, "nothing is left to ask");

        // Shorter rows bring more of them into view, round by round, and no
        // more rounds than a frame has.
        let s = session(1.0);
        row_step(&s);
        assert_eq!(s.told.borrow().len(), ROW_STEP_ROUNDS as usize);
        assert_eq!(s.with(ID, |t| t.has_pending()), Some(true));
    }

    #[test]
    fn a_step_ends_with_its_table_or_its_session() {
        let mut s = session(20.0);
        s.destroys = true;
        row_step(&s);
        assert_eq!(s.told.borrow().len(), 1);

        let s = session(20.0);
        s.ends.set(true);
        row_step(&s);
        assert!(s.told.borrow().is_empty());
    }
}

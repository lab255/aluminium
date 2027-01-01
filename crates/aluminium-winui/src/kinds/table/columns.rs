//! What the user can do with the columns from the header, in numbers: which one has
//! the keyboard, where one that is dragged goes, and how wide one has to be for what
//! is in it. Plain data, tested on every system; `head.rs` is the pointer and the keys.

use aluminium_core::protocol::{HostedPlacement, TextMeasurer};
use aluminium_core::rows::TableState;
use aluminium_windows::table_rules::{Resize, SORT_MARK};

use super::plan::Dress;

/// What the header shows of what the user does with it, by the columns' places.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Head {
    pub hovered: Option<usize>,
    pub pressed: Option<usize>,
    /// Before which column the one that is dragged would go.
    pub gap: Option<usize>,
}

/// Whether the keyboard has something to do in the header.
pub fn takes_keys(table: &TableState) -> bool {
    let model = table.model.as_ref().filter(|model| model.header);
    model.is_some_and(|model| model.columns.iter().any(|column| column.sortable))
}

/// The column that the keyboard begins with: the sorted one, or the first.
pub fn first(table: &TableState) -> usize {
    let sort = table.model.as_ref().and_then(|model| model.sort);
    sort.and_then(|sort| table.column_at(sort.column))
        .unwrap_or(0)
}

/// How far sideways the table has to be for column `index` to show, or as much of it
/// as there is room for.
pub fn shown_at(table: &TableState, index: usize) -> f64 {
    let left: f64 = (0..index).map(|i| f64::from(table.width_of(i))).sum();
    let right = left + f64::from(table.width_of(index));
    let (now, width) = (table.sideways(), table.viewport().0);
    now.max(right - width).min(left)
}

/// Before which column a title that is let go at `x` of the view would go.
pub fn gap_at(table: &TableState, x: f64) -> usize {
    let x = x + table.sideways();
    let count = table.model.as_ref().map_or(0, |model| model.columns.len());
    let mut left = 0.0;
    (0..count)
        .take_while(|i| {
            let width = f64::from(table.width_of(*i));
            let middle = left + width / 2.0;
            left += width;
            middle < x
        })
        .count()
}

/// The place of column `from` once it went to `gap`. `None`: where it is.
pub fn moved(from: usize, gap: usize) -> Option<usize> {
    let to = if gap > from { gap - 1 } else { gap };
    (to != from).then_some(to)
}

/// As wide as what is in column `index` needs, of the rows that are there.
pub fn fitted(
    table: &TableState,
    dress: &Dress,
    measure: &dyn TextMeasurer,
    index: usize,
) -> Option<f32> {
    let column = table.model.as_ref()?.columns.get(index)?;
    let sizes = &dress.sizes;
    let wide = |text: &str, style| match text {
        "" => 0.0,
        text => measure.measure(text, style, None).width,
    };
    let mark = match column.sortable {
        true => sizes.gap + SORT_MARK,
        false => 0.0,
    };
    let title = wide(&column.title, &dress.body) + mark;
    let cells = table.rows().filter_map(|row| row.cells.get(index));
    let needed = cells.fold(title, |most, cell| {
        let style = match cell.digits {
            true => &dress.digits,
            false => &dress.body,
        };
        let text = wide(&cell.text, style).max(wide(&cell.detail, &dress.detail));
        let icon = cell.icon.as_ref().map_or(0.0, |_| sizes.icon + sizes.gap);
        let hosted = match cell.hosted {
            Some(hosted) if hosted.placement == HostedPlacement::Fill => hosted.width,
            Some(hosted) if hosted.width > 0.0 => hosted.width + sizes.gap,
            _ => 0.0,
        };
        most.max(icon + text + hosted)
    });
    let needed = (needed + 2.0 * sizes.pad).ceil();
    Some(Resize::of(table, index)?.by(needed - table.width_of(index)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use aluminium_core::protocol::{
        ColumnId, HeuristicMeasurer, Mutation, RowEdit, RowId, SortDirection, TableCell,
        TableColumnSpec, TableModel, TableRow, TableSort, WidgetId,
    };
    use aluminium_core::rows::TablePolicy;
    use aluminium_windows::table_rules;

    const ID: WidgetId = WidgetId(7);

    /// Columns of 100, 50 and 150 in a view of 200.
    fn table() -> TableState {
        let mut t = TableState::new(TablePolicy::WIN32);
        let columns = [(1, 100.0), (2, 50.0), (3, 150.0)];
        let columns = columns.map(|(id, width)| TableColumnSpec::new(ColumnId(id), "abc", width));
        let mut model = TableModel::new(columns.into(), 40.0);
        model.header = true;
        t.set_model(ID, model);
        t.set_viewport(200.0, 100.0);
        t
    }

    fn change(t: &mut TableState, change: impl FnOnce(&mut TableModel)) {
        let mut model = t.model.clone().unwrap();
        change(&mut model);
        t.set_model(ID, model);
    }

    #[test]
    fn the_keyboard_has_a_header_that_sorts() {
        let mut t = table();
        assert!(!takes_keys(&t));
        change(&mut t, |model| model.columns[1].sortable = true);
        assert!(takes_keys(&t));
        assert_eq!(first(&t), 0);
        let sort = TableSort::new(ColumnId(2), SortDirection::Ascending);
        change(&mut t, |model| model.sort = Some(sort));
        assert_eq!(first(&t), 1);
        change(&mut t, |model| model.header = false);
        assert!(!takes_keys(&t));
    }

    #[test]
    fn a_column_is_shown_with_as_little_scrolling_as_it_takes() {
        let mut t = table();
        assert_eq!([0, 1, 2].map(|i| shown_at(&t, i)), [0.0, 0.0, 100.0]);
        t.scroll_sideways_to(70.0);
        assert_eq!([0, 1, 2].map(|i| shown_at(&t, i)), [0.0, 70.0, 100.0]);
        // No room for all of it: from its beginning.
        t.set_viewport(120.0, 100.0);
        assert_eq!(shown_at(&t, 2), 150.0);
    }

    #[test]
    fn a_title_goes_before_the_column_whose_middle_is_further() {
        let mut t = table();
        let gaps = |t: &TableState, x: [f64; 5]| x.map(|x| gap_at(t, x));
        let at = [-20.0, 49.0, 51.0, 126.0, 400.0];
        assert_eq!(gaps(&t, at), [0, 0, 1, 2, 3]);
        t.scroll_sideways_to(100.0);
        assert_eq!(gap_at(&t, 26.0), 2);
        // Before itself and after itself is where it is.
        let to = [0, 1, 2, 3].map(|gap| moved(1, gap));
        assert_eq!(to, [Some(0), None, None, Some(2)]);
    }

    #[test]
    fn a_column_fits_its_widest_cell_within_its_bounds() {
        let mut t = table();
        let edit = Mutation::EditRows {
            id: ID,
            revision: 1,
            edit: RowEdit::Splice {
                at: 0,
                removed: 0,
                inserted: 1,
            },
            anchor: aluminium_core::protocol::AnchorRule::KeepTop,
        };
        table_rules::apply(&mut t, &edit);
        let long = "a text that is longer than its title";
        let cells = vec![
            TableCell::text(long),
            TableCell::text("b"),
            TableCell::text("c"),
        ];
        t.put(ID, vec![TableRow::new(RowId(1), 0, 40.0, cells)]);
        let dress = super::super::plan::tests::dress(1.0);
        let wide = |text: &str| {
            let measure = HeuristicMeasurer;
            measure.measure(text, &dress.body, None).width + 24.0
        };
        let fit = |t: &TableState, i| fitted(t, &dress, &HeuristicMeasurer, i).unwrap();
        assert_eq!(fit(&t, 0), wide(long).ceil());
        assert_eq!(fit(&t, 1), wide("abc").ceil());
        change(&mut t, |model| {
            model.columns[0].max = Some(120.0);
            model.columns[1].sortable = true;
        });
        assert_eq!(fit(&t, 0), 120.0);
        assert_eq!(fit(&t, 1), (wide("abc") + 20.0).ceil());
    }
}

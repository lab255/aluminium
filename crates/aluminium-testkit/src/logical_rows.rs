//! Logical-row operations (`WAVE6.md` §3.9): `click_row(key)`,
//! `row_state(key)` and `rows_in_view()`, the same on the composed `List`
//! (one widget subtree per row) and on a native `Table` (rows the rows
//! core puts, no widget per row). Shared behaviour tests name rows by key
//! and never by widget, so one test runs on both lists.
//!
//! A row's key is its test identifier, the one stable name an app gives a
//! row that reaches the platform on both lists: `ListRow::test_id` on the
//! composed list, `TableRow::identifier` on a table. A title is never a
//! key: two rows may show the same one, and it changes with the row's
//! content.

use crate::scenario::{Input, PointerPress, ScenarioTarget};
use crate::tree::Tree;
use aluminium_core::inspect::TableRowSnapshot;
use aluminium_core::{Modifiers, PointerButton, WidgetId, WidgetKind};

/// What a row shows: whether it is selected and whether it can be.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct RowState {
    pub selected: bool,
    pub enabled: bool,
}

impl RowState {
    pub const SELECTED: RowState = RowState {
        selected: true,
        enabled: true,
    };
    pub const UNSELECTED: RowState = RowState {
        selected: false,
        enabled: true,
    };
    pub const DISABLED: RowState = RowState {
        selected: false,
        enabled: false,
    };
}

/// One row of a composed list, as the tree shows it.
struct ComposedRow {
    id: WidgetId,
    /// Its test identifier, if the app gave it one.
    key: Option<String>,
    name: String,
    enabled: bool,
}

/// The rows of composed list `list`, in document order: the descendants
/// with an accessible name whose nearest named ancestor is the list. A
/// `ListRow` names its surface with its title, and the tree carries names
/// but not roles; a row's own texts and accessories have no name of their
/// own, or a named ancestor (the row) nearer than the list.
fn composed_rows(tree: &Tree, list: WidgetId) -> Vec<ComposedRow> {
    let named_ancestor = |id: WidgetId| {
        let mut at = tree.node(id).and_then(|n| n.parent.container());
        while let Some(parent) = at {
            let node = tree.node(parent);
            if parent == list || node.is_some_and(|n| n.a11y_label.is_some()) {
                return Some(parent);
            }
            at = node.and_then(|n| n.parent.container());
        }
        None
    };
    tree.in_order()
        .into_iter()
        .filter(|n| n.a11y_label.is_some() && named_ancestor(n.id) == Some(list))
        .map(|n| ComposedRow {
            id: n.id,
            key: n.test_id.clone(),
            name: n.a11y_label.clone().unwrap_or_default(),
            enabled: n.state.as_ref().is_some_and(|s| s.enabled),
        })
        .collect()
}

fn is_table(tree: &Tree, list: WidgetId) -> Result<bool, String> {
    let node = tree.node(list).ok_or_else(|| format!("no widget {list}"))?;
    Ok(node.state.as_ref().map(|s| s.kind) == Some(WidgetKind::Table))
}

/// Scroll table `list` until row `top` is at its top. A composed list
/// (a backend without a native table) has no hook that scrolls it: the
/// step fails as that missing hook, which the backend's native table adds.
pub fn scroll_table(
    target: &mut dyn ScenarioTarget,
    list: WidgetId,
    top: u32,
) -> Result<(), String> {
    if !is_table(&target.tree(), list)? {
        return Err(crate::native::hooks::missing_hook_named("scroll_table"));
    }
    target.scroll_table(list, top)
}

/// Table row `key`, among the rows the table holds. A table only knows the
/// rows it holds: scroll a far row into view first.
fn table_row(
    target: &dyn ScenarioTarget,
    list: WidgetId,
    key: &str,
) -> Result<TableRowSnapshot, String> {
    let mut hits = target
        .table_rows(list)?
        .into_iter()
        .filter(|r| r.identifier == key);
    let hit = hits
        .next()
        .ok_or_else(|| format!("table {list} holds no row {key:?}"))?;
    if hits.next().is_some() {
        return Err(format!("table {list} holds two rows with the key {key:?}"));
    }
    Ok(hit)
}

/// The key of a row an operation has to name.
fn key_of(list: WidgetId, name: &str, key: Option<&str>) -> Result<String, String> {
    match key {
        Some(key) if !key.is_empty() => Ok(key.to_string()),
        _ => Err(format!(
            "row {name:?} of {list} has no test identifier to name it by"
        )),
    }
}

fn composed_row(tree: &Tree, list: WidgetId, key: &str) -> Result<ComposedRow, String> {
    let mut hits = composed_rows(tree, list)
        .into_iter()
        .filter(|r| r.key.as_deref() == Some(key));
    let hit = hits
        .next()
        .ok_or_else(|| format!("list {list} has no row {key:?}"))?;
    if hits.next().is_some() {
        return Err(format!("list {list} has two rows with the key {key:?}"));
    }
    Ok(hit)
}

/// Click row `key` of `list` with `modifiers`, as the user would.
pub fn click_row(
    target: &mut dyn ScenarioTarget,
    list: WidgetId,
    key: &str,
    modifiers: Modifiers,
) -> Result<(), String> {
    let tree = target.tree();
    if is_table(&tree, list)? {
        let index = table_row(target, list, key)?.index;
        return target.click_table_row(list, index, modifiers);
    }
    let row = composed_row(&tree, list, key)?;
    let (window, frame) = target.window_frame(row.id)?;
    let (x, y) = (frame.x + frame.width / 2.0, frame.y + frame.height / 2.0);
    let press = PointerPress::new(PointerButton::Primary).modifiers(modifiers);
    target.input(&Input::PointerDown {
        window,
        x,
        y,
        press,
    })?;
    target.input(&Input::PointerUp {
        window,
        x,
        y,
        press,
    })
}

/// Press the row of `list` whose key is `key` as assistive technology does:
/// the table's row, or the composed row's widget.
pub fn press_row(target: &mut dyn ScenarioTarget, list: WidgetId, key: &str) -> Result<(), String> {
    let tree = target.tree();
    if is_table(&tree, list)? {
        let index = table_row(target, list, key)?.index;
        return target.press_table_row(list, index);
    }
    let (id, action) = (
        composed_row(&tree, list, key)?.id,
        aluminium_core::AccessibilityAction::Press,
    );
    target.input(&Input::PerformAccessibility { id, action })
}

/// Ask for the context menu of the row of `list` whose key is `key`, as a
/// secondary click on it: the table's row (the rows core picks what the
/// menu acts on), or the composed row's widget.
pub fn context_click_row(
    target: &mut dyn ScenarioTarget,
    list: WidgetId,
    key: &str,
) -> Result<(), String> {
    let tree = target.tree();
    if is_table(&tree, list)? {
        let index = table_row(target, list, key)?.index;
        return target.context_click_table_row(list, index);
    }
    let row = composed_row(&tree, list, key)?;
    target.input(&Input::SecondaryClick {
        id: row.id,
        x: 4.0,
        y: 4.0,
    })
}

/// The state of row `key` of `list`.
pub fn row_state(
    target: &dyn ScenarioTarget,
    list: WidgetId,
    key: &str,
) -> Result<RowState, String> {
    let tree = target.tree();
    if is_table(&tree, list)? {
        let row = table_row(target, list, key)?;
        let selection = target.table_selection(list)?;
        return Ok(RowState {
            selected: selection.ranges.iter().any(|r| r.contains(row.index)),
            enabled: row.enabled,
        });
    }
    let row = composed_row(&tree, list, key)?;
    Ok(RowState {
        selected: target.a11y_selected(row.id)?,
        enabled: row.enabled,
    })
}

/// The keys of the rows of `list` in view, top to bottom: on a table the
/// rows it shows, on a composed list the rows that are not hidden and
/// whose frame meets the list's.
pub fn rows_in_view(target: &dyn ScenarioTarget, list: WidgetId) -> Result<Vec<String>, String> {
    let tree = target.tree();
    if is_table(&tree, list)? {
        let shown = target.table_rows_in_view(list)?;
        let rows = target.table_rows(list)?;
        return shown
            .iter()
            .map(|index| {
                let row = rows.iter().find(|r| r.index == *index).ok_or_else(|| {
                    format!("table {list} shows row {index}, which it does not hold")
                })?;
                key_of(list, &row.title, Some(&row.identifier))
            })
            .collect();
    }
    let (_, bounds) = target.window_frame(list)?;
    let mut keys = Vec::new();
    for row in composed_rows(&tree, list) {
        if tree.effectively_hidden(row.id) {
            continue;
        }
        let (_, frame) = target.window_frame(row.id)?;
        // Rows go top to bottom: past the list's bottom edge, none follows
        // in view (a long composed list is not read row by row to its end).
        if frame.height > 0.0 && frame.y >= bounds.y + bounds.height {
            break;
        }
        let meets = frame.y < bounds.y + bounds.height
            && frame.y + frame.height > bounds.y
            && frame.height > 0.0;
        if meets {
            keys.push(key_of(list, &row.name, row.key.as_deref())?);
        }
    }
    Ok(keys)
}

/// Table `list` is scrolled to the end of its rows, whose keys are `keys`:
/// the last one is in view, and the first is the one that is there by the
/// rows' heights.
pub fn at_the_end(
    target: &dyn ScenarioTarget,
    list: WidgetId,
    keys: &[String],
) -> Result<(), String> {
    let have = rows_in_view(target, list)?;
    if have.is_empty() || !keys.ends_with(&have) {
        return Err(format!(
            "expected the last rows of {keys:?} in view, found {have:?}"
        ));
    }
    let shown = target.table_rows_in_view(list)?;
    let rows = target.table_rows(list)?;
    let heights = rows.iter().filter(|r| shown.contains(&r.index));
    let heights: Vec<f32> = heights.map(|r| r.height).collect();
    fills(&heights, have.len() == keys.len(), target.table_room(list)?)
}

/// Whether rows of these `heights`, the last ones of a table, fill a view
/// that is `room` high with none too many: without the first there would be
/// room left. `all` is said where the table has no more.
fn fills(heights: &[f32], all: bool, room: f32) -> Result<(), String> {
    let sum: f32 = heights.iter().sum();
    let first = heights.first().copied().unwrap_or(0.0);
    // A frame is rounded to the display's pixels.
    let near = 0.5;
    match (sum + near >= room || all) && sum - first < room + near {
        true => Ok(()),
        false => Err(format!(
            "{} rows, {sum} points high, are in a view for {room}",
            heights.len()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::fills;

    #[test]
    fn the_rows_at_the_end_are_as_many_as_fit() {
        // Nine rows of 40 in 348 points: the first is cut.
        for (rows, all, fit) in [
            (8, false, false),
            (9, false, true),
            (10, false, false),
            (3, true, true),
            (10, true, false),
        ] {
            let have = fills(&vec![40.0; rows], all, 348.0);
            assert_eq!(have.is_ok(), fit, "{rows} rows, all {all}: {have:?}");
        }
    }
}

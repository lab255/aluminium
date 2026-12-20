//! Logical-row operations (`WAVE6.md` §3.9): `click_row(key)`,
//! `row_state(key)` and `rows_in_view()`, the same on the composed `List`
//! (one widget subtree per row) and on a native `Table` (rows the rows
//! core puts, no widget per row). Shared behaviour tests name rows by key
//! and never by widget, so one test runs on both lists.
//!
//! A row's key is its title: on the composed list, the row's accessible
//! name up to its first `", "` (a subtitle read with the name follows it);
//! on a table, the first cell's title. App keys never reach the tree, and
//! the title is the one name both lists show.

use crate::scenario::{Input, PointerPress, ScenarioTarget};
use crate::tree::Tree;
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
    key: String,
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
        .map(|n| {
            let name = n.a11y_label.clone().unwrap_or_default();
            let key = name.split(", ").next().unwrap_or_default().to_string();
            ComposedRow {
                id: n.id,
                key,
                enabled: n.state.as_ref().is_some_and(|s| s.enabled),
            }
        })
        .collect()
}

fn is_table(tree: &Tree, list: WidgetId) -> Result<bool, String> {
    let node = tree.node(list).ok_or_else(|| format!("no widget {list}"))?;
    Ok(node.state.as_ref().map(|s| s.kind) == Some(WidgetKind::Table))
}

/// The index of table row `key` among the rows the table holds. A table
/// only knows the rows it holds: scroll a far row into view first.
fn table_index(target: &dyn ScenarioTarget, list: WidgetId, key: &str) -> Result<u32, String> {
    let rows = target.table_rows(list)?;
    let mut hits = rows.iter().filter(|r| r.title == key);
    let hit = hits
        .next()
        .ok_or_else(|| format!("table {list} holds no row {key:?}"))?;
    if hits.next().is_some() {
        return Err(format!("table {list} holds two rows titled {key:?}"));
    }
    Ok(hit.index)
}

fn composed_row(tree: &Tree, list: WidgetId, key: &str) -> Result<ComposedRow, String> {
    let mut hits = composed_rows(tree, list)
        .into_iter()
        .filter(|r| r.key == key);
    let hit = hits
        .next()
        .ok_or_else(|| format!("list {list} has no row {key:?}"))?;
    if hits.next().is_some() {
        return Err(format!("list {list} has two rows titled {key:?}"));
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
        let index = table_index(target, list, key)?;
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

/// The state of row `key` of `list`.
pub fn row_state(
    target: &dyn ScenarioTarget,
    list: WidgetId,
    key: &str,
) -> Result<RowState, String> {
    let tree = target.tree();
    if is_table(&tree, list)? {
        let index = table_index(target, list, key)?;
        let selection = target.table_selection(list)?;
        // A table's disabled rows come from the rows core's `row_info`
        // (W6-B); the reference has no readback for them yet.
        return Ok(RowState {
            selected: selection.ranges.iter().any(|r| r.contains(index)),
            enabled: true,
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
                rows.iter()
                    .find(|r| r.index == *index)
                    .map(|r| r.title.clone())
                    .ok_or_else(|| {
                        format!("table {list} shows row {index}, which it does not hold")
                    })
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
        let meets = frame.y < bounds.y + bounds.height
            && frame.y + frame.height > bounds.y
            && frame.height > 0.0;
        if meets {
            keys.push(row.key);
        }
    }
    Ok(keys)
}

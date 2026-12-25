//! The commands for what is not a plain widget: menus, toolbars, file
//! dialogs, tables, cell grids and pickers.

use super::{field, labelled, number, reachable, text, unblocked, widget, window};
use aluminium_core::headless::HeadlessUi;
use aluminium_core::protocol::{NativeMenu, NativeMenuEntry, ToolbarItemKind};
use aluminium_core::{Modifiers, PointerButton, WidgetId, WidgetKind};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

/// The widget the command names by its `id`, or the only one of `kind`.
fn only(ui: &HeadlessUi, command: &Value, kind: WidgetKind) -> Result<WidgetId, String> {
    if command.get("id").is_some() {
        return widget(ui, command);
    }
    if let Some(name) = command.get("of").and_then(Value::as_str) {
        return named(ui, &json!({ "label": name }));
    }
    let mut all = ui.widgets.iter().filter(|(_, w)| w.kind == kind);
    match (all.next(), all.next()) {
        (Some((id, _)), None) => reachable(ui, *id),
        (None, _) => Err(format!("no {kind:?}")),
        _ => Err(format!(
            "several {kind:?} widgets: name one by `id`, or its label by `of`"
        )),
    }
}

/// The widget the command names by its `id` or its `label`: the text in it,
/// its placeholder, or what assistive technology calls it.
pub(super) fn named(ui: &HeadlessUi, command: &Value) -> Result<WidgetId, String> {
    if command.get("id").is_some() {
        return widget(ui, command);
    }
    let label = text(command, "label")?;
    let called = ui
        .widgets
        .iter()
        .find(|(_, w)| w.a11y_label.as_deref() == Some(label) || w.placeholder == label);
    match called {
        Some((id, _)) => reachable(ui, *id),
        None => labelled(ui, command),
    }
}

fn wire<T: DeserializeOwned>(command: &Value, name: &str) -> Result<T, String> {
    serde_json::from_value(field(command, name)?.clone())
        .map_err(|e| format!("`{name}` is not one: {e}"))
}

fn index(command: &Value, name: &str) -> Result<u32, String> {
    field(command, name)?
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| format!("`{name}` must be an index"))
}

fn path(command: &Value) -> Result<Vec<String>, String> {
    wire(command, "path")
}

fn menu(shown: &NativeMenu) -> Value {
    json!({
        "title": shown.title,
        "items": shown.entries.iter().map(|entry| match entry {
            NativeMenuEntry::Item(i) => json!({
                "title": i.title,
                "enabled": i.enabled,
                "checked": i.checked,
                "shortcut": i.shortcut,
            }),
            NativeMenuEntry::Submenu(m) => menu(m),
            _ => Value::Null,
        }).collect::<Vec<_>>(),
    })
}

fn context_menu(ui: &HeadlessUi) -> Value {
    ui.context_menu
        .as_ref()
        .map_or(Value::Null, |shown| menu(&shown.menu))
}

fn table(ui: &HeadlessUi, id: WidgetId) -> Value {
    let table = ui.table(id);
    let columns = table.model.iter().flat_map(|m| m.columns.iter());
    let rows: Vec<_> = (0..table.count)
        .filter_map(|i| Some((i, table.row(i)?)))
        .collect();
    json!({
        "columns": columns.map(|c| c.title.clone()).collect::<Vec<_>>(),
        "count": table.count,
        "built": rows.len(),
        "rows": rows.iter().map(|&(i, row)| json!({
            "index": i,
            "cells": row.cells.iter().map(|c| c.text.clone()).collect::<Vec<_>>(),
            "height": table.height_of(i),
            "enabled": row.enabled,
        })).collect::<Vec<_>>(),
        "selected": table.selection.iter().flat_map(|r| r.first..r.first + r.count).collect::<Vec<_>>(),
    })
}

fn toolbar(ui: &HeadlessUi, command: &Value) -> Result<Value, String> {
    let id = window(command)?;
    let window = ui.windows.get(&id).ok_or("no such window")?;
    let items = window.toolbar.iter().flat_map(|t| t.items.iter());
    Ok(items
        .map(|i| {
            let (kind, title, text) = match &i.kind {
                ToolbarItemKind::Search { placeholder } => (
                    "Search",
                    placeholder.as_str(),
                    window.toolbar_search_text.get(&i.id).cloned(),
                ),
                ToolbarItemKind::Button => ("Button", i.title.as_str(), None),
                ToolbarItemKind::Separator => ("Separator", "", None),
                _ => ("FlexibleSpace", "", None),
            };
            json!({ "title": title, "kind": kind, "enabled": i.enabled, "text": text })
        })
        .collect())
}

pub(super) fn run(ui: &mut HeadlessUi, name: &str, command: &Value) -> Result<Value, String> {
    match name {
        "menus" => {
            return Ok(ui
                .menu_bar
                .as_ref()
                .map_or(Value::Null, |bar| bar.iter().map(menu).collect()))
        }
        "openMenus" => ui.open_menu_bar(),
        "closeMenus" => ui.close_menu_bar(),
        "menu" => {
            let path = path(command)?;
            ui.choose_menu_item(&path.iter().map(String::as_str).collect::<Vec<_>>())?;
        }
        "contextMenu" => {
            let id = named(ui, command)?;
            ui.request_context_menu(id, 1.0, 1.0);
            return Ok(context_menu(ui));
        }
        "contextItems" => return Ok(context_menu(ui)),
        "choose" => {
            let path = path(command)?;
            ui.choose_context_menu_item(&path.iter().map(String::as_str).collect::<Vec<_>>())?;
        }
        "dismiss" => ui.dismiss_context_menu(),
        "toolbar" => return toolbar(ui, command),
        "toolbarClick" => {
            let window = unblocked(ui, window(command)?)?;
            let title = text(command, "title")?;
            let item = ui
                .toolbar_item(window, title)
                .ok_or_else(|| format!("no toolbar item {title:?}"))?
                .id;
            ui.click_toolbar(window, item)?;
        }
        "toolbarSearch" => {
            let window = unblocked(ui, window(command)?)?;
            let prompt = text(command, "prompt")?;
            let items = ui.windows[&window].toolbar.iter().flat_map(|t| &t.items);
            let field = items
                .into_iter()
                .find(|i| matches!(&i.kind, ToolbarItemKind::Search { placeholder } if placeholder == prompt))
                .ok_or_else(|| format!("no search field {prompt:?}"))?
                .id;
            ui.search_toolbar(window, field, text(command, "text")?);
        }
        "files" => {
            let mut dialogs: Vec<_> = ui.file_dialogs.iter().collect();
            dialogs.sort_by_key(|(id, _)| **id);
            return Ok(dialogs
                .into_iter()
                .map(|(_, d)| {
                    json!({
                        "kind": format!("{:?}", d.kind),
                        "window": d.window.0,
                        "options": d.options,
                    })
                })
                .collect());
        }
        "file" => {
            let id = ui.file_dialogs.keys().min().copied();
            let paths: Vec<String> = wire(command, "paths")?;
            let paths = paths.into_iter().map(Into::into).collect();
            ui.finish_file_dialog(id.ok_or("no file dialog")?, paths);
        }
        "table" => return Ok(table(ui, only(ui, command, WidgetKind::Table)?)),
        "row" => {
            let id = only(ui, command, WidgetKind::Table)?;
            let row = index(command, "index")?;
            match text(command, "do")? {
                "click" => {
                    let modifiers = match command.get("modifiers") {
                        Some(Value::String(s)) if s == "primary" => Modifiers::PRIMARY,
                        Some(_) => wire(command, "modifiers")?,
                        None => Modifiers::NONE,
                    };
                    ui.click_row_with(id, row, modifiers);
                }
                "doubleClick" => ui.double_click_row(id, row),
                "menu" => {
                    ui.context_click_row(id, Some(row));
                    return Ok(context_menu(ui));
                }
                "return" => {
                    ui.press_return_in_table(id);
                }
                other => return Err(format!("a row has no `{other}`")),
            }
        }
        "header" => {
            let id = only(ui, command, WidgetKind::Table)?;
            let column = index(command, "column")? as usize;
            let model = ui.table(id).model.as_ref();
            let column = model.and_then(|m| m.columns.get(column));
            let column = column.ok_or("no such column")?.id;
            ui.click_table_header(id, column);
        }
        "scrollRows" => {
            let id = only(ui, command, WidgetKind::Table)?;
            ui.scroll_table_to(id, index(command, "top")?);
        }
        "cells" => {
            let id = only(ui, command, WidgetKind::CellGrid)?;
            let grid = ui.grid(id);
            let cells = grid.snapshot();
            return Ok(json!({
                "size": [cells.size.0, cells.size.1],
                "rows": grid.text().lines().collect::<Vec<_>>(),
                "cursor": cells.cursor.map(|c| [c.row, c.column]),
                "input": grid.input,
            }));
        }
        "typeCells" => {
            let id = only(ui, command, WidgetKind::CellGrid)?;
            ui.focus(id);
            ui.type_cells(id, text(command, "text")?);
        }
        "pointer" => {
            let id = named(ui, command)?;
            let window = ui.window_of(id);
            let frame = ui.absolute_frame(id);
            let by = |name: &str| command.get(name).and_then(Value::as_f64).unwrap_or(0.0) as f32;
            let x = frame.x + frame.width / 2.0 + by("dx");
            let y = frame.y + frame.height / 2.0 + by("dy");
            match text(command, "phase")? {
                "down" => {
                    ui.pointer_down(window, x, y, PointerButton::Primary);
                }
                "move" => ui.pointer_move(window, x, y),
                "up" => ui.pointer_up(window, x, y, PointerButton::Primary),
                other => return Err(format!("a pointer has no phase `{other}`")),
            }
        }
        "focus" => {
            let id = named(ui, command)?;
            ui.focus(id);
        }
        "focused" => return Ok(json!(ui.focused().map(|id| id.0))),
        "adjust" => {
            let id = named(ui, command)?;
            ui.adjust_accessibility(id, number(command, "value")?);
        }
        other => return Err(format!("unknown driver command `{other}`")),
    }
    Ok(Value::Null)
}

//! A list of rows: a `ListView`, which makes containers for the rows near
//! the viewport and asks this file to fill them.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

use aluminium_core::protocol::{
    Event, Mutation, Prop, RowEdit, RowRange, RowRef, TableRow, TableSelection, TableSemantics,
    WidgetId,
};
use windows_core::{EventRevoker, IInspectable, Interface};

use super::app::Session;
use super::widgets::{refuse, Kind, Widget};
use super::Result;
use crate::bindings::*;
use crate::handler;

pub(crate) struct Table {
    list: ListView,
    revision: u64,
    count: u32,
    row_height: f32,
    /// The rows the core gave, by index.
    rows: BTreeMap<u32, TableRow>,
    /// The containers on or near the screen, by index.
    shown: BTreeMap<u32, (SelectorItem, TextBlock)>,
    reported: Option<(u64, RowRange)>,
    /// The selected row, as both sides know it.
    selected: Option<u32>,
    /// The core's edit or selection is being applied.
    ours: Rc<Cell<bool>>,
}

impl Table {
    pub(crate) fn new(
        session: &Rc<Session>,
        id: WidgetId,
        events: &mut Vec<EventRevoker>,
    ) -> Result<(Self, UIElement)> {
        let list = ListView::new()?;
        // A container's content; a template can only be written as XAML. In high
        // contrast the row has its own pair of colours: no plate behind it.
        let template: DataTemplate = XamlReader::Load(
            r#"<DataTemplate xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"><TextBlock HighContrastAdjustment="None" TextTrimming="CharacterEllipsis" VerticalAlignment="Center"/></DataTemplate>"#,
        )?
        .cast()?;
        list.cast::<IItemsControl>()?.SetItemTemplate(&template)?;
        let base = list.cast::<IListViewBase>()?;
        let me = Rc::downgrade(session);
        events.push(base.ContainerContentChanging(handler!(
            move |args: ContainerContentChangingEventArgs| {
                if let Some(me) = me.upgrade() {
                    if let Err(e) = container_changed(&me, id, args) {
                        me.fail(super::app::error(e));
                    }
                }
            }
        ))?);
        let ours = Rc::new(Cell::new(false));
        let me = Rc::downgrade(session);
        let quiet = ours.clone();
        events.push(
            list.cast::<ISelector>()?
                .SelectionChanged(handler!(move || {
                    if let (Some(me), false) = (me.upgrade(), quiet.get()) {
                        selection_changed(&me, id);
                    }
                }))?,
        );
        let element = list.cast()?;
        Ok((
            Self {
                list,
                revision: 0,
                count: 0,
                row_height: 0.0,
                rows: BTreeMap::new(),
                shown: BTreeMap::new(),
                reported: None,
                selected: None,
                ours,
            },
            element,
        ))
    }

    pub(crate) fn set_prop(&mut self, prop: Prop, missing: &mut Vec<String>) -> Result<()> {
        match prop {
            Prop::TableModel(model) => {
                if model.semantics != TableSemantics::List || model.columns.len() > 1 {
                    missing.push("a table with columns".into());
                }
                let mode = match model.selection {
                    TableSelection::None => ListViewSelectionMode::None,
                    TableSelection::Single => ListViewSelectionMode::Single,
                    _ => {
                        missing.push("a list with many selected rows".into());
                        ListViewSelectionMode::None
                    }
                };
                self.row_height = model.row_height;
                self.list.cast::<IListViewBase>()?.SetSelectionMode(mode)?;
            }
            Prop::TableLook(None) | Prop::TableActivates(_) => {}
            // The core sends its Fluent look to every backend on Windows;
            // the control has its own, in every theme.
            Prop::TableLook(Some(_)) => {
                static SAID: std::sync::Once = std::sync::Once::new();
                SAID.call_once(|| eprintln!("aluminium-winui: a list's look is not applied"));
            }
            other => refuse("a list", &other, missing),
        }
        Ok(())
    }

    fn fill(&self, index: u32) -> Result<()> {
        let Some((container, block)) = self.shown.get(&index) else {
            return Ok(());
        };
        let row = self.rows.get(&index);
        let text = row
            .and_then(|r| r.cells.first())
            .map_or("", |cell| cell.text.as_str());
        block.SetText(text)?;
        let height = row.map_or(self.row_height, |r| r.height);
        let element = container.cast::<IFrameworkElement>()?;
        element.SetMinHeight(f64::from(height))?;
        element.SetHeight(f64::from(height))?;
        container
            .cast::<IControl>()?
            .SetIsEnabled(row.is_none_or(|r| r.enabled))?;
        let object = container.cast::<DependencyObject>()?;
        let label = row.map_or("", |r| if r.label.is_empty() { text } else { &r.label });
        AutomationProperties::SetName(&object, label)?;
        AutomationProperties::SetAutomationId(&object, row.map_or("", |r| &r.identifier))
    }

    /// Splice the control's items, and what is known by index.
    fn splice(&mut self, at: u32, removed: u32, inserted: u32) -> Result<()> {
        let items = self.list.cast::<IItemsControl>()?.Items()?;
        for _ in 0..removed {
            items.RemoveAt(at)?;
        }
        for i in 0..inserted {
            // What an item is does not matter: a row is known by its place.
            let item: IInspectable = windows_reference::IReference::from(at + i).into();
            items.InsertAt(at + i, &item)?;
        }
        self.count = self.count - removed + inserted;
        let moved = |index: u32| {
            if index < at {
                Some(index)
            } else if index < at + removed {
                None
            } else {
                Some(index - removed + inserted)
            }
        };
        self.rows = std::mem::take(&mut self.rows)
            .into_iter()
            .filter_map(|(i, row)| Some((moved(i)?, row)))
            .collect();
        self.selected = self.selected.and_then(moved);
        Ok(())
    }

    fn visible(&self) -> Option<RowRange> {
        let (first, last) = (*self.shown.keys().next()?, *self.shown.keys().next_back()?);
        let last = last.min(self.count.checked_sub(1)?);
        RowRange::new(first, last.checked_sub(first)? + 1)
    }
}

fn container_changed(
    session: &Session,
    id: WidgetId,
    args: &ContainerContentChangingEventArgs,
) -> Result<()> {
    let index = args.ItemIndex()?;
    let container = args.ItemContainer()?;
    // Our own edits raise this too, while the widget is borrowed: they only
    // take containers away, and lay the rest out later.
    let mut widgets = session.widgets.borrow_mut();
    let Some(Widget {
        kind: Kind::Table(table),
        ..
    }) = widgets.get_mut(&id.0)
    else {
        return Ok(());
    };
    table.shown.retain(|_, (known, _)| *known != container);
    if args.InRecycleQueue()? {
        return Ok(());
    }
    let Ok(index) = u32::try_from(index) else {
        return Ok(());
    };
    let block: TextBlock = container
        .cast::<IContentControl>()?
        .ContentTemplateRoot()?
        .cast()?;
    args.SetHandled(true)?;
    table.shown.insert(index, (container, block));
    table.fill(index)?;
    drop(widgets);
    session.later();
    Ok(())
}

/// Tell the core which rows are near the screen, for each list where that
/// changed.
pub(crate) fn report_visible(session: &Session) {
    let mut events = Vec::new();
    for (id, widget) in session.widgets.borrow_mut().iter_mut() {
        let Kind::Table(table) = &mut widget.kind else {
            continue;
        };
        let Some(rows) = table.visible() else {
            continue;
        };
        if table.reported != Some((table.revision, rows)) {
            table.reported = Some((table.revision, rows));
            events.push(Event::RowsVisible {
                id: WidgetId(*id),
                revision: table.revision,
                rows,
            });
        }
    }
    for event in events {
        session.emit(event);
    }
}

fn selection_changed(session: &Rc<Session>, id: WidgetId) {
    let event = {
        let mut widgets = session.widgets.borrow_mut();
        let Some(Widget {
            kind: Kind::Table(table),
            ..
        }) = widgets.get_mut(&id.0)
        else {
            return;
        };
        let now = table
            .list
            .cast::<ISelector>()
            .and_then(|s| s.SelectedIndex())
            .ok()
            .and_then(|i| u32::try_from(i).ok());
        if now == table.selected {
            return;
        }
        table.selected = now;
        Event::RowSelectionChanged {
            id,
            revision: table.revision,
            ranges: now.and_then(|i| RowRange::new(i, 1)).into_iter().collect(),
            lead: now.map(|i| RowRef::new(i, table.rows.get(&i).map(|r| r.id))),
        }
    };
    session.emit(event);
}

/// Apply a list's mutation; `false` for any other.
pub(crate) fn apply(
    session: &Session,
    mutation: &Mutation,
    missing: &mut Vec<String>,
) -> Result<bool> {
    let (Mutation::EditRows { id, .. }
    | Mutation::PutRows { id, .. }
    | Mutation::ReleaseRows { id, .. }
    | Mutation::ForgetRowHeights { id }
    | Mutation::SelectRows { id, .. }
    | Mutation::ScrollToRow { id, .. }) = mutation
    else {
        return Ok(false);
    };
    let mut widgets = session.widgets.borrow_mut();
    let Some(Widget {
        kind: Kind::Table(table),
        ..
    }) = widgets.get_mut(&id.0)
    else {
        return Ok(true);
    };
    let ours = table.ours.clone();
    ours.set(true);
    let done = change(table, mutation, missing);
    ours.set(false);
    drop(widgets);
    session.later();
    done.map(|()| true)
}

fn change(table: &mut Table, mutation: &Mutation, missing: &mut Vec<String>) -> Result<()> {
    match mutation {
        Mutation::EditRows { revision, edit, .. } => {
            table.revision = *revision;
            match edit {
                RowEdit::Splice {
                    at,
                    removed,
                    inserted,
                } => table.splice(*at, *removed, *inserted)?,
                RowEdit::Reset { count, held } if held.is_empty() => {
                    table.rows.clear();
                    let all = table.count;
                    table.splice(0, all, *count)?;
                }
                other => missing.push(format!("{other:?} of a list")),
            }
        }
        Mutation::PutRows { rows, .. } => {
            for row in rows {
                let cell = row.cells.first();
                if cell.is_some_and(|c| !c.detail.is_empty() || c.icon.is_some()) {
                    missing.push("a list's row with a detail or an icon".into());
                }
                if row.cells.iter().any(|c| c.hosted.is_some()) {
                    missing.push("a widget in a list's row".into());
                }
                table.rows.insert(row.index, row.clone());
                table.fill(row.index)?;
            }
        }
        Mutation::ReleaseRows { rows, .. } => {
            table.rows.retain(|_, row| !rows.contains(&row.id));
        }
        Mutation::SelectRows { ranges, .. } => {
            let index = ranges.first().map(|r| r.first);
            if index != table.selected {
                table.selected = index;
                table
                    .list
                    .cast::<ISelector>()?
                    .SetSelectedIndex(index.map_or(-1, |i| i as i32))?;
            }
        }
        Mutation::ScrollToRow { index, .. } => {
            let items = table.list.cast::<IItemsControl>()?.Items()?;
            let item = items.GetAt(*index)?;
            table.list.cast::<IListViewBase>()?.ScrollIntoView(&item)?;
        }
        _ => {}
    }
    Ok(())
}

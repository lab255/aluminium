//! `WidgetKind::Table` on GTK (W6-I, `WAVE6.md` §3.4's GTK column): a
//! `GtkListView` for a list, a `GtkColumnView` for a table, in a
//! `GtkScrolledWindow`.
//!
//! * **Model.** The rows are a `GListModel` of position objects
//!   ([`rows::RowsModel`]); what the table holds, its heights, the anchor,
//!   its selection and the requests the row step sends are
//!   [`TableState`], the headless reference's rules on a height
//!   index (as W6-F's Win32 table and W6-G's AppKit table). A list item
//!   factory binds a reused [`cells::CellView`] to a position from the rows
//!   held; a row not held is a placeholder (its height, nothing else) and a
//!   miss.
//! * **Look.** Without a `TableLook` (a table in the platform's preset)
//!   libadwaita's styles draw: `.data-table` for a table, `.rich-list` for
//!   a list, `.navigation-sidebar` for `TableStyle::Sidebar`. With one (a
//!   kit, and a `List`, whose composed twin is the core's drawing:
//!   `lists-pair`), generated CSS draws it ([`look`]). The header is
//!   `theme::table_header_height` tall (ruling A).
//! * **Positions.** GTK estimates the rows it has not bound from those it
//!   has, so its offset of a row far from the viewport is not the model's.
//!   The two are mapped through the anchor, the topmost row in view and
//!   its distance from the top edge, which both place alike
//!   ([`Table::sync_from_native`], [`Table::push_scroll`]). Every scroll
//!   (the wheel, a kinetic swipe, the scroll bar, an accessibility client)
//!   moves GTK's adjustment, so the model follows from there.
//! * **The row step** ([`step`]) runs in the handler the backend connects
//!   after GTK's own to the frame clock's `layout` signal: GTK has bound
//!   the rows in view by then. It hands each request to the core and
//!   applies the reply at once, at most `ROW_STEP_ROUNDS` rounds a frame,
//!   and brings GTK up to date after each ([`Table::flush`]): cells of rows
//!   put, heights, the selection, the scroll position, the hosts. A change
//!   queues another layout, which the frame clock repeats before painting.
//! * **Selection.** Clicks and rubber-band drags select natively
//!   (`GtkSingleSelection`, `GtkMultiSelection`, `GtkNoSelection`) and are
//!   reported; keys that move the selection, typing and Ctrl-A are the
//!   core's (`RowSelectIntent`, `TableTypeSelect`), taken in the window's
//!   key dispatch before GTK's list sees them ([`key`]). Return activates
//!   only while `TableActivates` says so, and assistive technology presses a
//!   row by an action of GTK's row widget ([`press`]).
//! * **Sorting** is the core's: a sortable column has a sorter that finds
//!   every row equal, so its header is clickable; a click is reported as
//!   `SortRequested`, and the mark follows `TableModel.sort`.
//! * **Hosted cells** live in one layer over the rows ([`layer`]), one host
//!   per `CellKey`, placed at the cell's bounds in the same layout pass; a
//!   host whose row is out of view moves far outside the clip, never
//!   hidden.

mod cells;
pub(super) mod driver;
mod layer;
mod look;
mod press;
mod rows;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use aluminium_core::inspect::{FrameTime, PresentedFrame, PresentedRow};
use aluminium_core::protocol::{
    ActivationTargets, CellKey, ColumnId, Event, HostedPlacement, Key, Modifiers, Mutation, Prop,
    Rect, RowEdit, RowRange, RowRef, RowSeparators, SortDirection, TableModel, TableRow,
    TableSelection, TableSemantics, TableStyle, TextAlign, WidgetId,
};
use aluminium_core::rows::{KeyOutcome, TablePolicy, TableState, ROW_STEP_ROUNDS};
use aluminium_core::theme::ThemePlace;
use gtk4::glib;
use gtk4::prelude::*;

use super::canvas::Canvas;
use super::pointer::Input;
use super::Shared;
use cells::{CellView, Paint};
use layer::HostLayer;
use rows::{RowItem, RowsModel, GONE};

pub(crate) use look::TableCss;

/// Where a host whose row is out of view goes: far above the rows, where
/// the clip never shows it (it stays mapped: hiding a focused widget drops
/// its focus).
const AWAY: f32 = -1_000_000.0;

/// How many frame times are kept for the driver.
const FRAME_TIMES_KEPT: usize = 8192;

/// How many layout passes may try to bring GTK's scroll position to the
/// model's anchor before GTK's own position is taken as it is (GTK
/// cannot scroll as far as the model thinks: its estimate of the rows'
/// height is shorter).
const PUSH_TRIES: u8 = 6;

/// The column that was dragged to make `shown` of the order `model`, and its
/// place there: the one without which the two are the same.
fn dragged_column(model: &[ColumnId], shown: &[ColumnId]) -> Option<(ColumnId, u32)> {
    if model.len() != shown.len() || model == shown {
        return None;
    }
    model.iter().find_map(|dragged| {
        let others = |order: &[ColumnId]| -> Vec<ColumnId> {
            order.iter().copied().filter(|id| id != dragged).collect()
        };
        let to = shown.iter().position(|id| id == dragged)?;
        (others(model) == others(shown)).then_some((*dragged, to as u32))
    })
}

/// Every table of a backend, in [`Shared`].
pub(crate) struct Tables {
    by_id: HashMap<WidgetId, Rc<Table>>,
    /// The row step is running: a request made meanwhile waits for the
    /// next.
    stepping: bool,
    /// The sliders in cells that the pointer drags.
    drags: aluminium_core::backend::SliderDrags,
    pub(crate) css: TableCss,
    started: Instant,
    frame_times: Vec<FrameTime>,
    /// The frame clock's frame the rounds below were spent in.
    frame: i64,
    rounds: u32,
}

impl Default for Tables {
    fn default() -> Self {
        Self {
            by_id: HashMap::new(),
            stepping: false,
            drags: Default::default(),
            css: TableCss::default(),
            started: Instant::now(),
            frame_times: Vec::new(),
            frame: -1,
            rounds: 0,
        }
    }
}

/// The view GTK shows: a list view or a column view, and its selection.
struct View {
    widget: gtk4::Widget,
    /// `Some` for a column view: its columns, in the model's order.
    columns: Option<Vec<(ColumnId, gtk4::ColumnViewColumn)>>,
    selection: gtk4::SelectionModel,
    mode: TableSelection,
    semantics: TableSemantics,
    header: bool,
    /// The generated look class on the view, if any.
    class: String,
}

impl View {
    fn list(&self) -> Option<gtk4::ListView> {
        self.widget.downcast_ref::<gtk4::ListView>().cloned()
    }

    fn column_view(&self) -> Option<gtk4::ColumnView> {
        self.widget.downcast_ref::<gtk4::ColumnView>().cloned()
    }

    /// GTK's scroll-to on whichever view it is.
    fn scroll_to(&self, index: u32, flags: gtk4::ListScrollFlags, info: Option<gtk4::ScrollInfo>) {
        if let Some(list) = self.list() {
            list.scroll_to(index, flags, info);
        } else if let Some(columns) = self.column_view() {
            columns.scroll_to(index, None::<&gtk4::ColumnViewColumn>, flags, info);
        }
    }
}

/// What is left to bring GTK up to date ([`Table::flush`]).
#[derive(Default)]
struct Pending {
    /// The view must be built again (the semantics or the columns' kind
    /// changed).
    view: bool,
    columns: bool,
    look: bool,
    /// Rows whose cells show something new.
    content: BTreeSet<u32>,
    /// Every bound row shows something new.
    all: bool,
    selection: bool,
}

/// A primary press on a row.
#[derive(Clone)]
struct Press {
    index: u32,
    /// Which click of a series on this row it is; 0 for none.
    count: u32,
    modifiers: Modifiers,
    /// How far down the table was scrolled, points.
    offset: f64,
    /// Which button or finger pressed it.
    input: Rc<Input>,
}

struct Inner {
    state: TableState,
    paint: Option<Rc<Paint>>,
    hosts: HashMap<CellKey, HostLayer>,
    pending: Pending,
    /// Layout passes left to bring GTK's scroll position to the model's.
    push_tries: u8,
    /// The model's position moved since the last paint ([`Inner::move_native`]).
    model_moved: bool,
    /// The last push: the row, where GTK had it, and the adjustment's value
    /// set. GTK places its rows at its next allocation, so until the row
    /// moves the push waits (a second push in the same layout pass would
    /// read the old places and overshoot).
    pushed: Option<(u32, Option<f64>, f64)>,
    /// When the frame's work began: the first change since the last frame.
    work_began: Option<Instant>,
    /// The press, until GTK's selection has followed it.
    press: Option<Press>,
    /// The press, until its release.
    held: Option<Press>,
    /// The sliders in its rows that are dragged, and what by.
    dragged: Vec<(Rc<Input>, WidgetId)>,
    /// The last row a click landed on (the lead GTK selected).
    clicked_lead: Option<u32>,
    /// Whether the view had the focus as a press asked for a context menu
    /// (`None`: no press asked; the Menu key did, from the focused view).
    focus_before_menu: Option<bool>,
    /// The opening of the context menu whose closing is watched.
    menu_watched: Option<u64>,
    frame: Option<Rect>,
    /// Placeholders bound (GTK's binds of rows not held).
    bound_misses: u64,
}

impl Inner {
    /// The model's position moved (an edit, a scroll to a row, new
    /// heights): GTK is brought to it, and GTK's own adjustments until the
    /// frame is painted (it keeps its own anchor through an edit) are not
    /// the user's.
    fn move_native(&mut self) {
        self.push_tries = PUSH_TRIES;
        self.model_moved = true;
    }

    fn touched(&mut self) {
        if self.work_began.is_none() {
            self.work_began = Some(Instant::now());
        }
        self.state.dirty = true;
    }
}

/// One table's native parts and state.
pub(crate) struct Table {
    pub(crate) id: WidgetId,
    shared: Weak<Shared>,
    /// What the core frames: the scrolled window, and over it the hosts'
    /// clip.
    pub(crate) root: Canvas,
    scrolled: gtk4::ScrolledWindow,
    /// The rows' area, which clips the hosts.
    clip: HostLayer,
    rows: RowsModel,
    view: RefCell<Option<View>>,
    inner: RefCell<Inner>,
    /// Set while the backend changes GTK's selection or scroll position,
    /// whose signals are then not the user's.
    pushing: Cell<bool>,
    /// Set while a factory binds: the table's state is read, never
    /// borrowed for writing, meanwhile.
    binding: Cell<bool>,
    presses: press::Presses,
}

// ---------------------------------------------------------------------------
// Registry

/// Table `id`.
pub(crate) fn get(shared: &Shared, id: WidgetId) -> Option<Rc<Table>> {
    shared.tables.try_borrow().ok()?.by_id.get(&id).cloned()
}

fn all(shared: &Shared) -> Vec<Rc<Table>> {
    let Ok(tables) = shared.tables.try_borrow() else {
        return Vec::new();
    };
    let mut all: Vec<_> = tables.by_id.values().cloned().collect();
    all.sort_by_key(|t| t.id);
    all
}

/// Create table `id`, with its view for the `TableModel` among `props`.
pub(crate) fn create(shared: &Rc<Shared>, id: WidgetId, props: &[Prop]) -> Rc<Table> {
    let root = Canvas::new();
    let scrolled = gtk4::ScrolledWindow::new();
    scrolled.set_policy(gtk4::PolicyType::Automatic, gtk4::PolicyType::Automatic);
    scrolled.set_overlay_scrolling(true);
    let clip = HostLayer::default();
    root.put(&scrolled, Rect::default());
    root.put(&clip, Rect::default());
    let table = Rc::new(Table {
        id,
        shared: Rc::downgrade(shared),
        root,
        scrolled,
        clip,
        rows: RowsModel::default(),
        view: RefCell::new(None),
        inner: RefCell::new(Inner {
            state: TableState::new(TablePolicy::GTK),
            paint: None,
            hosts: HashMap::new(),
            pending: Pending::default(),
            push_tries: 0,
            model_moved: false,
            pushed: None,
            work_began: None,
            press: None,
            held: None,
            dragged: Vec::new(),
            clicked_lead: None,
            focus_before_menu: None,
            menu_watched: None,
            frame: None,
            bound_misses: 0,
        }),
        pushing: Cell::new(false),
        binding: Cell::new(false),
        presses: Default::default(),
    });
    let model = props.iter().rev().find_map(|p| match p {
        Prop::TableModel(m) => Some((**m).clone()),
        _ => None,
    });
    let model = model.unwrap_or_else(|| {
        TableModel::new(
            vec![aluminium_core::protocol::TableColumnSpec::new(
                ColumnId(0),
                "",
                0.0,
            )],
            24.0,
        )
    });
    table.build_view(&model);
    table.watch_scroll();
    table.watch_host_drags();
    shared.tables.borrow_mut().by_id.insert(id, table.clone());
    table
}

/// Widget `id` goes. If it is a slider that is dragged in a cell, this is
/// what to report after the batch: the release may never reach the table.
pub(crate) fn slider_goes(shared: &Shared, id: WidgetId) -> Option<Event> {
    let mut tables = shared.tables.try_borrow_mut().ok()?;
    for table in tables.by_id.values() {
        let mut inner = table.inner.borrow_mut();
        inner.dragged.retain(|(_, slider)| *slider != id);
    }
    tables.drags.end(id)
}

/// How many sliders in tables are dragged (for the test driver).
pub(crate) fn dragged_sliders(shared: &Shared) -> usize {
    let tables = shared.tables.borrow();
    let dragged = tables
        .by_id
        .values()
        .map(|t| t.inner.borrow().dragged.len());
    dragged.sum()
}

/// `table` was destroyed.
pub(crate) fn destroyed(table: &Table) {
    if let Some(shared) = table.shared() {
        if let Ok(mut tables) = shared.tables.try_borrow_mut() {
            tables.by_id.remove(&table.id);
            if let Some(view) = table.view.borrow().as_ref() {
                tables.css.remove(&view.class);
            }
        }
    }
    // GTK's items go with the model.
    table.scrolled.set_child(None::<&gtk4::Widget>);
}

/// The view widget of table `id`, the control assistive technology and
/// the focus see.
pub(crate) fn view_widget(table: &Table) -> gtk4::Widget {
    table
        .view
        .borrow()
        .as_ref()
        .map_or_else(|| table.scrolled.clone().upcast(), |v| v.widget.clone())
}

// ---------------------------------------------------------------------------
// Props

/// A table prop; false if `prop` is not one.
pub(crate) fn apply_prop(table: &Rc<Table>, prop: &Prop) -> bool {
    match prop {
        Prop::TableModel(model) => {
            let model = (**model).clone();
            let rebuild = table.view.borrow().as_ref().is_none_or(|v| {
                let wants_columns = wants_column_view(&model);
                v.semantics != model.semantics
                    || v.columns.is_some() != wants_columns
                    || v.mode != model.selection
            });
            {
                let mut inner = table.inner.borrow_mut();
                inner.state.set_model(table.id, model.clone());
                inner.pending.columns = true;
                inner.pending.look = true;
                inner.pending.all = true;
                inner.pending.selection = true;
                inner.pending.view |= rebuild;
                inner.move_native();
                inner.touched();
            }
            table.flush();
            true
        }
        Prop::TableLook(look) => {
            {
                let mut inner = table.inner.borrow_mut();
                inner.state.set_look(look.as_deref().copied());
                inner.pending.look = true;
                inner.pending.all = true;
                inner.touched();
            }
            table.flush();
            true
        }
        Prop::TableActivates(activates) => {
            table.inner.borrow_mut().state.activates = *activates;
            true
        }
        Prop::AccessibilityActions(actions) => {
            table.offer_press(*actions);
            true
        }
        Prop::Enabled(enabled) => {
            // The table and everything in it: GTK's list takes no click or
            // key while insensitive.
            crate::linux::pointer::set_sensitive(&table.root, *enabled);
            false
        }
        _ => false,
    }
}

/// The core changed the frame: the scrolled window fills it, and the
/// hosts' clip is the rows' area below the header.
pub(crate) fn frame_changed(table: &Table, frame: Rect) {
    table.inner.borrow_mut().frame = Some(frame);
    table.layout_parts();
}

fn wants_column_view(model: &TableModel) -> bool {
    !(model.semantics == TableSemantics::List && model.columns.len() == 1 && !model.header)
}

// ---------------------------------------------------------------------------
// Mutations

/// A table mutation.
pub(crate) fn apply_mutation(shared: &Rc<Shared>, m: &Mutation) {
    let id = match m {
        Mutation::EditRows { id, .. }
        | Mutation::PutRows { id, .. }
        | Mutation::ReleaseRows { id, .. }
        | Mutation::ForgetRowHeights { id }
        | Mutation::SelectRows { id, .. }
        | Mutation::ScrollToRow { id, .. }
        | Mutation::RowLocated { id, .. } => *id,
        other => {
            aluminium_core::unhandled!("gtk", "Mutation", other);
            return;
        }
    };
    let Some(table) = get(shared, id) else {
        eprintln!("aluminium-gtk: a table mutation for {id}, which is no table");
        return;
    };
    let mut turned = false;
    match m {
        Mutation::EditRows {
            revision,
            edit,
            anchor,
            ..
        } => table.edit_rows(*revision, edit, *anchor),
        Mutation::PutRows { rows, .. } => {
            let mut inner = table.inner.borrow_mut();
            for r in rows {
                inner.pending.content.insert(r.index);
                let was = inner.state.row(r.index).is_none_or(|row| row.enabled);
                turned |= was != r.enabled;
            }
            inner.state.put(id, rows.clone());
            inner.move_native();
            inner.touched();
        }
        Mutation::ReleaseRows { rows, .. } => {
            let mut inner = table.inner.borrow_mut();
            let released: Vec<u32> = rows
                .iter()
                .filter_map(|r| inner.state.index_of(*r))
                .collect();
            inner.state.release(rows);
            inner.pending.content.extend(released);
        }
        Mutation::ForgetRowHeights { .. } => {
            let mut inner = table.inner.borrow_mut();
            inner.state.forget_heights();
            inner.pending.all = true;
            inner.move_native();
            inner.touched();
        }
        Mutation::SelectRows { ranges, lead, .. } => {
            let mut inner = table.inner.borrow_mut();
            inner.state.select(id, ranges.clone(), *lead);
            inner.pending.selection = true;
            inner.touched();
        }
        Mutation::ScrollToRow { index, align, .. } => {
            let mut inner = table.inner.borrow_mut();
            inner.state.scroll_to_row(id, *index, *align);
            inner.move_native();
            inner.touched();
        }
        Mutation::RowLocated {
            request,
            revision,
            row,
            ..
        } => table
            .inner
            .borrow_mut()
            .state
            .set_located(*request, *revision, *row),
        _ => {}
    }
    table.flush();
    if turned {
        // Its text may be the same, and then no frame comes of it.
        table.sync_rows();
    }
}

impl Table {
    fn shared(&self) -> Option<Rc<Shared>> {
        self.shared.upgrade()
    }

    /// One `EditRows`: the model first, then GTK's rows, which must agree
    /// with the model's count when GTK asks.
    fn edit_rows(
        &self,
        revision: u64,
        edit: &RowEdit,
        anchor: aluminium_core::protocol::AnchorRule,
    ) {
        let (applied, held_before) = {
            let mut inner = self.inner.borrow_mut();
            let held_before: BTreeMap<aluminium_core::protocol::RowId, u32> = inner
                .state
                .snapshot_rows()
                .into_iter()
                .map(|r| (r.id, r.index))
                .collect();
            let was = inner.state.revision;
            inner.state.edit(self.id, revision, edit.clone(), anchor);
            let applied = inner.state.revision != was;
            if applied {
                inner.pending.selection = true;
                inner.pending.all = true;
                inner.move_native();
                inner.touched();
            }
            (applied, held_before)
        };
        if !applied {
            return;
        }
        self.pushing.set(true);
        match edit {
            RowEdit::Splice {
                at,
                removed,
                inserted,
            } => self.rows.splice(*at, *removed, *inserted),
            RowEdit::Move { from, count, to } => self.rows.move_rows(*from, *count, *to),
            RowEdit::Reset { count, held } => {
                self.rows.reset(*count, &rows::kept(&held_before, held));
            }
            other => {
                eprintln!("aluminium-gtk: an edit this table does not know: {other:?}");
            }
        }
        self.pushing.set(false);
    }

    // -----------------------------------------------------------------------
    // The view

    /// Build the view for `model`: a list view or a column view, its
    /// factories and its selection.
    fn build_view(self: &Rc<Self>, model: &TableModel) {
        // A view built before lets go of the rows: a list view left
        // holding them would keep handling their changes after it is
        // gone (GTK's criticals on every edit, then a crash).
        if let Some(old) = self.view.borrow_mut().take() {
            if let Some(list) = old.list() {
                list.set_model(None::<&gtk4::SelectionModel>);
                list.set_factory(None::<&gtk4::ListItemFactory>);
            } else if let Some(columns) = old.column_view() {
                columns.set_model(None::<&gtk4::SelectionModel>);
            }
        }
        let selection: gtk4::SelectionModel = match model.selection {
            TableSelection::Single => {
                let s = gtk4::SingleSelection::new(Some(self.rows.clone()));
                s.set_autoselect(false);
                s.set_can_unselect(true);
                s.set_selected(gtk4::INVALID_LIST_POSITION);
                s.upcast()
            }
            TableSelection::Multiple => gtk4::MultiSelection::new(Some(self.rows.clone())).upcast(),
            _ => gtk4::NoSelection::new(Some(self.rows.clone())).upcast(),
        };
        let weak = Rc::downgrade(self);
        selection.connect_selection_changed(move |selection, _, _| {
            if let Some(table) = weak.upgrade() {
                table.native_selection_changed(selection);
            }
        });
        let (widget, columns): (gtk4::Widget, _) = if wants_column_view(model) {
            let view = gtk4::ColumnView::new(Some(selection.clone()));
            view.set_tab_behavior(gtk4::ListTabBehavior::Item);
            view.set_enable_rubberband(model.selection == TableSelection::Multiple);
            let factory = gtk4::SignalListItemFactory::new();
            let weak = Rc::downgrade(self);
            factory.connect_bind(move |_, object| {
                if let (Some(table), Some(row)) =
                    (weak.upgrade(), object.downcast_ref::<gtk4::ColumnViewRow>())
                {
                    if let Some(item) = row.item().and_downcast::<RowItem>() {
                        item.set_row(Some(row.upcast_ref()));
                        table.configure_row(&item, row.upcast_ref());
                    }
                }
            });
            factory.connect_unbind(|_, object| {
                if let Some(row) = object.downcast_ref::<gtk4::ColumnViewRow>() {
                    if let Some(item) = row.item().and_downcast::<RowItem>() {
                        item.set_row(None);
                    }
                }
            });
            view.set_row_factory(Some(&factory));
            let weak = Rc::downgrade(self);
            if let Some(sorter) = view.sorter() {
                sorter.connect_changed(move |sorter, _| {
                    if let Some(table) = weak.upgrade() {
                        table.native_sort_changed(sorter);
                    }
                });
            }
            let weak = Rc::downgrade(self);
            view.columns().connect_items_changed(move |_, _, _, _| {
                if let Some(table) = weak.upgrade() {
                    table.native_columns_moved();
                }
            });
            (view.upcast(), Some(Vec::new()))
        } else {
            let factory = self.cell_factory(None);
            let view = gtk4::ListView::new(Some(selection.clone()), Some(factory));
            view.set_tab_behavior(gtk4::ListTabBehavior::Item);
            view.set_enable_rubberband(model.selection == TableSelection::Multiple);
            (view.upcast(), None)
        };
        widget.add_css_class("alu-table");
        widget.set_focusable(true);
        self.connect_input(&widget);
        self.scrolled.set_child(Some(&widget));
        self.view.replace(Some(View {
            widget,
            columns,
            selection,
            mode: model.selection,
            semantics: model.semantics,
            header: model.header,
            class: format!("alu-table-{}", self.id.0),
        }));
    }

    /// A factory of cell views for column `column` (`None`: a list's one
    /// column).
    fn cell_factory(self: &Rc<Self>, column: Option<ColumnId>) -> gtk4::SignalListItemFactory {
        let factory = gtk4::SignalListItemFactory::new();
        factory.connect_setup(|_, object| {
            if let Some(item) = object.downcast_ref::<gtk4::ListItem>() {
                item.set_child(Some(&CellView::default()));
                // GTK activates nothing: a double click is the backend's.
                item.set_activatable(false);
            }
        });
        let weak = Rc::downgrade(self);
        factory.connect_bind(move |_, object| {
            let Some(table) = weak.upgrade() else { return };
            let Some(list_item) = object.downcast_ref::<gtk4::ListItem>() else {
                return;
            };
            let (Some(item), Some(cell)) = (
                list_item.item().and_downcast::<RowItem>(),
                list_item.child().and_downcast::<CellView>(),
            ) else {
                return;
            };
            item.bind_cell(cell.upcast_ref());
            if column.is_none() {
                item.set_row(Some(list_item.upcast_ref()));
                table.configure_row(&item, list_item.upcast_ref());
            }
            table.configure_cell(&cell, item.index(), column);
        });
        factory.connect_unbind(move |_, object| {
            let Some(list_item) = object.downcast_ref::<gtk4::ListItem>() else {
                return;
            };
            let (Some(item), Some(cell)) = (
                list_item.item().and_downcast::<RowItem>(),
                list_item.child().and_downcast::<CellView>(),
            ) else {
                return;
            };
            item.unbind_cell(cell.upcast_ref());
            if column.is_none() {
                item.set_row(None);
            }
        });
        factory
    }

    /// Show row `index`'s cell of `column` in `cell`: the row's if held,
    /// else a placeholder (and a miss).
    fn configure_cell(&self, cell: &CellView, index: u32, column: Option<ColumnId>) {
        let Ok(mut inner) = self.inner.try_borrow_mut() else {
            // Bound while the state is being changed: the flush that
            // follows shows every bound row.
            self.binding.set(true);
            return;
        };
        let Some(paint) = inner.paint.clone() else {
            inner.pending.all = true;
            return;
        };
        let state = &inner.state;
        let col = match column {
            Some(c) => state.column_at(c),
            None => Some(0),
        };
        let Some(col) = col else { return };
        let align = state
            .model
            .as_ref()
            .and_then(|m| m.columns.get(col))
            .map_or(TextAlign::Start, |c| c.align);
        let header = state.model.as_ref().is_some_and(|m| m.header);
        if index == GONE || index >= state.count {
            cell.configure(None, None, index, col, align, &paint);
            return;
        }
        let row = state.row(index);
        cell.set_height(state.height_of(index));
        cell.set_lead(header.then_some(paint.lead));
        cell.configure(
            row.and_then(|r| r.cells.get(col)),
            row.map(|r| r.id),
            index,
            col,
            align,
            &paint,
        );
        if row.is_none() {
            // A placeholder: the row step asks for the rows in view
            // (`RowsVisible`); GTK also binds rows around the viewport,
            // which nobody sees yet.
            inner.bound_misses += 1;
        }
    }

    /// Row-level state of row `index` on its list item or column-view row:
    /// whether it can be selected, its accessible name and description, and
    /// the row widget's state classes.
    fn configure_row(&self, item: &RowItem, list_item: &glib::Object) {
        let index = item.index();
        let Ok(inner) = self.inner.try_borrow() else {
            self.binding.set(true);
            return;
        };
        let state = &inner.state;
        let row = (index != GONE).then(|| state.row(index)).flatten();
        let enabled = row.is_none_or(|r| r.enabled);
        let label = row.map(accessible_name).unwrap_or_default();
        let help = row.map(|r| r.help.clone()).unwrap_or_default();
        drop(inner);
        if let Some(li) = list_item.downcast_ref::<gtk4::ListItem>() {
            li.set_selectable(enabled);
            li.set_activatable(false);
            li.set_accessible_label(&label);
            li.set_accessible_description(&help);
        } else if let Some(r) = list_item.downcast_ref::<gtk4::ColumnViewRow>() {
            r.set_selectable(enabled);
            r.set_activatable(false);
            r.set_accessible_label(&label);
            r.set_accessible_description(&help);
        }
    }

    /// The state classes of the rows GTK shows (disabled, alternate), and the
    /// press assistive technology finds on them (`press.rs`), set once a row's widget is in the view. Never while GTK binds it: the
    /// row widget is new then and not yet owned by the view, and a
    /// reference taken and dropped from Rust would finalize it.
    fn sync_rows(self: &Rc<Self>) {
        let Ok(inner) = self.inner.try_borrow() else {
            return;
        };
        let state = &inner.state;
        let alternating = state
            .model
            .as_ref()
            .is_some_and(|m| m.separators == RowSeparators::Alternating);
        let rows: Vec<(RowItem, bool, bool)> = self
            .rows
            .live_items()
            .into_iter()
            .filter(|item| item.index() != GONE)
            .map(|item| {
                let index = item.index();
                let enabled = state.row(index).is_none_or(|r| r.enabled);
                (item, enabled, alternating && index % 2 == 1)
            })
            .collect();
        drop(inner);
        for (item, enabled, alternate) in rows {
            if let Some(widget) = row_widget_of(&item) {
                set_class(&widget, "alu-row-disabled", !enabled);
                set_class(&widget, "alu-alt", alternate);
                if !self.presses.is_idle() {
                    self.sync_press(&widget, enabled);
                }
            }
        }
    }

    /// Lay the scrolled window and the hosts' clip out in the frame.
    fn layout_parts(&self) {
        let (frame, header) = {
            let inner = self.inner.borrow();
            let Some(frame) = inner.frame else { return };
            (frame, self.header_height_with(&inner))
        };
        let (w, h) = (frame.width, frame.height);
        self.root
            .set_frame(&self.scrolled, Rect::new(0.0, 0.0, w, h));
        let header = header as f32;
        self.root.set_frame(
            self.clip.canvas(),
            Rect::new(0.0, header, w, (h - header).max(0.0)),
        );
    }

    /// The header's height: none without a header.
    fn header_height_with(&self, inner: &Inner) -> f64 {
        let shows = inner.state.model.as_ref().is_some_and(|m| m.header);
        if !shows {
            return 0.0;
        }
        inner.paint.as_ref().map_or(0.0, |p| p.header)
    }

    /// The header as GTK laid it out: its height, or none.
    fn native_header_height(&self) -> f64 {
        let view = self.view.borrow();
        let Some(columns) = view.as_ref().and_then(View::column_view) else {
            return 0.0;
        };
        let Some(header) = columns.first_child() else {
            return 0.0;
        };
        if !header.is_visible() {
            return 0.0;
        }
        f64::from(header.height())
    }

    // -----------------------------------------------------------------------
    // Bringing GTK up to date

    /// Apply what is pending to GTK: the view, the columns and the look,
    /// the cells of rows that changed, the selection and the hosts. Never
    /// holds the state's borrow across a call into GTK that may bind.
    pub(crate) fn flush(self: &Rc<Self>) {
        let Some(shared) = self.shared() else { return };
        self.ensure_paint(&shared);
        let (rebuild, columns, look, all, content, selection) = {
            let mut inner = self.inner.borrow_mut();
            let p = std::mem::take(&mut inner.pending);
            let all = p.all || self.binding.replace(false);
            (p.view, p.columns, p.look, all, p.content, p.selection)
        };
        if rebuild {
            let model = self.inner.borrow().state.model.clone();
            if let Some(model) = model {
                self.build_view(&model);
                self.reapply_a11y(&shared);
            }
        }
        if columns || rebuild {
            self.sync_columns();
        }
        if look || columns || rebuild {
            self.sync_look(&shared);
            self.layout_parts();
        }
        if all || rebuild {
            self.refresh_bound(None);
        } else if !content.is_empty() {
            self.refresh_bound(Some(&content));
        }
        if selection || rebuild {
            self.sync_selection();
        }
        self.place_hosts();
    }

    /// Read the theme's fonts and metrics, once per theme.
    fn ensure_paint(&self, shared: &Shared) {
        let theme = shared
            .core
            .theme_at(ThemePlace::Widget(self.id))
            .or_else(|| shared.core.theme_at(ThemePlace::App));
        let Some(theme) = theme else { return };
        let (sidebar, same) = {
            let inner = self.inner.borrow();
            let model = inner.state.model.as_ref();
            let sidebar = model.is_some_and(|m| m.style == TableStyle::Sidebar);
            let paint = inner.paint.as_ref();
            let same = paint.is_some_and(|p| p.theme == theme && p.sidebar == sidebar);
            (sidebar, same)
        };
        if same {
            return;
        }
        let paint = Rc::new(Paint::new(theme, sidebar, shared.layout_measurer.clone()));
        let mut inner = self.inner.borrow_mut();
        inner.paint = Some(paint);
        inner.pending.all = true;
        inner.pending.look = true;
    }

    /// The accessibility props, again on a view built anew.
    fn reapply_a11y(&self, shared: &Shared) {
        let state = shared.state.borrow();
        let Some(entry) = state.widgets.get(&self.id) else {
            return;
        };
        let node = view_widget(self);
        if let Some(label) = &entry.state.a11y_label {
            node.update_property(&[gtk4::accessible::Property::Label(label)]);
        }
        if let Some(help) = &entry.state.a11y_help {
            node.update_property(&[gtk4::accessible::Property::Description(help)]);
        }
        if let Some(identifier) = &entry.state.a11y_identifier {
            node.set_widget_name(identifier);
        }
    }

    /// The column view's columns: the model's, in its order, at its widths
    /// (a column 0 points wide fills what the others leave), with the sort
    /// mark; the header shown or hidden.
    fn sync_columns(self: &Rc<Self>) {
        let model = self.inner.borrow().state.model.clone();
        let Some(model) = model else { return };
        let (view, existing) = {
            let view = self.view.borrow();
            let Some(v) = view.as_ref() else { return };
            let Some(cv) = v.column_view() else {
                drop(view);
                if let Some(v) = self.view.borrow_mut().as_mut() {
                    v.header = model.header;
                }
                return;
            };
            (cv, v.columns.clone().unwrap_or_default())
        };
        self.pushing.set(true);
        let same_ids = existing.len() == model.columns.len()
            && existing
                .iter()
                .zip(&model.columns)
                .all(|((id, _), spec)| *id == spec.id);
        let columns: Vec<(ColumnId, gtk4::ColumnViewColumn)> = if same_ids {
            // GTK moves a column the user drops: back, unless the model did.
            for (at, (_, column)) in (0u32..).zip(&existing) {
                if view.columns().item(at).as_ref() != Some(column.upcast_ref()) {
                    view.insert_column(at, column);
                }
            }
            existing
        } else {
            for (_, column) in &existing {
                view.remove_column(column);
            }
            model
                .columns
                .iter()
                .map(|spec| {
                    let column = gtk4::ColumnViewColumn::new(
                        Some(&spec.title),
                        Some(self.cell_factory(Some(spec.id))),
                    );
                    view.append_column(&column);
                    let weak = Rc::downgrade(self);
                    let id = spec.id;
                    column.connect_fixed_width_notify(move |column| {
                        if let Some(table) = weak.upgrade() {
                            table.native_column_resized(id, column.fixed_width());
                        }
                    });
                    (spec.id, column)
                })
                .collect()
        };
        let widths = whole_widths(&model.columns);
        for (((_, column), spec), width) in columns.iter().zip(&model.columns).zip(widths) {
            column.set_title(Some(&spec.title));
            column.set_resizable(spec.resizable);
            if spec.width > 0.0 {
                // The core has shared the table's width among the flexible
                // columns: GTK adds nothing, or a column the user made
                // narrower would grow back.
                column.set_expand(false);
                column.set_fixed_width(width);
            } else {
                column.set_fixed_width(-1);
                column.set_expand(true);
            }
            if spec.sortable {
                if column.sorter().is_none() {
                    // Finds every row equal: it only makes the header
                    // clickable. The rows are never sorted by GTK.
                    let sorter = gtk4::CustomSorter::new(|_, _| gtk4::Ordering::Equal);
                    column.set_sorter(Some(&sorter));
                }
            } else {
                column.set_sorter(None::<&gtk4::Sorter>);
            }
        }
        view.set_reorderable(model.reorderable_columns);
        view.set_show_row_separators(false);
        view.set_show_column_separators(false);
        // The sort mark from the model.
        let sorted = model.sort.and_then(|s| {
            columns
                .iter()
                .find(|(id, _)| *id == s.column)
                .map(|(_, c)| (c.clone(), s.direction))
        });
        match sorted {
            Some((column, direction)) => view.sort_by_column(
                Some(&column),
                if direction == SortDirection::Descending {
                    gtk4::SortType::Descending
                } else {
                    gtk4::SortType::Ascending
                },
            ),
            None => view.sort_by_column(None, gtk4::SortType::Ascending),
        }
        if let Some(header) = view.first_child() {
            header.set_visible(model.header);
        }
        self.pushing.set(false);
        if let Some(v) = self.view.borrow_mut().as_mut() {
            v.columns = Some(columns);
            v.header = model.header;
        }
        self.align_titles();
    }

    /// Each header title aligned as its column's cells are (a number
    /// column's at the trailing edge).
    fn align_titles(&self) {
        let (model, view) = {
            let inner = self.inner.borrow();
            let view = self.view.borrow();
            (
                inner.state.model.clone(),
                view.as_ref().and_then(View::column_view),
            )
        };
        let (Some(model), Some(view)) = (model, view) else {
            return;
        };
        let Some(header) = view.first_child() else {
            return;
        };
        let mut title = header.first_child();
        for spec in &model.columns {
            let Some(button) = title else { break };
            if let Some(label) = descendant_label(&button) {
                let end = spec.align == TextAlign::End;
                label.set_hexpand(true);
                label.set_xalign(if end {
                    1.0
                } else if spec.align == TextAlign::Center {
                    0.5
                } else {
                    0.0
                });
            }
            title = button.next_sibling();
        }
    }

    /// The style classes and generated look of the view.
    fn sync_look(&self, shared: &Shared) {
        let (model, look, paint) = {
            let inner = self.inner.borrow();
            (
                inner.state.model.clone(),
                inner.state.look,
                inner.paint.clone(),
            )
        };
        let Some(model) = model else { return };
        let view = self.view.borrow();
        let Some(v) = view.as_ref() else { return };
        let widget = &v.widget;
        let class = v.class.clone();
        widget.add_css_class(&class);
        let platform = look.is_none();
        for (c, on) in [
            (
                "data-table",
                platform
                    && model.semantics == TableSemantics::Table
                    && model.style != TableStyle::Sidebar,
            ),
            (
                "rich-list",
                platform
                    && model.semantics == TableSemantics::List
                    && model.style != TableStyle::Sidebar,
            ),
            (
                "navigation-sidebar",
                platform && model.style == TableStyle::Sidebar,
            ),
            ("alu-look", !platform),
            ("alu-lines", model.separators == RowSeparators::Lines),
            ("alu-no-header", !model.header),
        ] {
            set_class(widget, c, on);
        }
        if platform {
            if let Some(list) = v.list() {
                list.set_show_separators(model.separators == RowSeparators::Lines);
            } else if let Some(columns) = v.column_view() {
                columns.set_show_row_separators(model.separators == RowSeparators::Lines);
            }
        } else if let Some(list) = v.list() {
            list.set_show_separators(false);
        }
        let mut css = String::new();
        if let Some(paint) = &paint {
            css.push_str(&look::geometry_rules(
                &class,
                paint.header,
                paint.lead,
                paint.pad,
            ));
        }
        if let Some(look) = &look {
            css.push_str(&look::look_rules(&class, look));
            if let Some(paint) = &paint {
                css.push_str(&look::ring_rules(&class, look, &paint.theme));
            }
        }
        drop(view);
        let mut tables = shared.tables.borrow_mut();
        tables.css.set(&class, css);
        tables.css.flush();
    }

    /// Configure the cells and rows bound now (all, or the rows in `only`)
    /// from the rows held.
    fn refresh_bound(&self, only: Option<&BTreeSet<u32>>) {
        let items: Vec<RowItem> = match only {
            None => self.rows.live_items(),
            Some(only) => only.iter().filter_map(|i| self.rows.live(*i)).collect(),
        };
        let columns = self.view.borrow().as_ref().and_then(|v| v.columns.clone());
        for item in items {
            if let Some(row) = item.row() {
                self.configure_row(&item, &row);
            }
            for cell in item.cells() {
                let Some(cell) = cell.downcast_ref::<CellView>() else {
                    continue;
                };
                let column = match &columns {
                    Some(cols) => {
                        let col = cell.shown().column;
                        let Some((id, _)) = self.column_of_cell(cell, cols, col) else {
                            continue;
                        };
                        Some(id)
                    }
                    None => None,
                };
                self.configure_cell(cell, item.index(), column);
            }
        }
    }

    /// Which column a bound cell is in: the column view's cell widget is
    /// a child of the column's cell; the order of a row's cells is the
    /// columns' order on screen.
    fn column_of_cell(
        &self,
        cell: &CellView,
        columns: &[(ColumnId, gtk4::ColumnViewColumn)],
        fallback: usize,
    ) -> Option<(ColumnId, gtk4::ColumnViewColumn)> {
        // The cell's parent (GTK's cell widget) among its row's children.
        let parent = cell.parent()?;
        let row = parent.parent()?;
        let mut child = row.first_child();
        let mut at = 0usize;
        while let Some(w) = child {
            if w == parent {
                break;
            }
            at += 1;
            child = w.next_sibling();
        }
        let view = self.view.borrow();
        let cv = view.as_ref()?.column_view()?;
        let shown = cv
            .columns()
            .item(at as u32)
            .and_downcast::<gtk4::ColumnViewColumn>();
        match shown {
            Some(shown) => columns.iter().find(|(_, c)| *c == shown).cloned(),
            None => columns.get(fallback).cloned(),
        }
    }

    /// Make GTK's selection the model's.
    fn sync_selection(&self) {
        let (ranges, lead, anchor, mode, count) = {
            let inner = self.inner.borrow();
            let s = &inner.state;
            (
                s.selection.clone(),
                s.lead,
                s.selection_anchor,
                s.selects(),
                s.count,
            )
        };
        let view = self.view.borrow();
        let Some(v) = view.as_ref() else { return };
        self.pushing.set(true);
        // GTK's own anchor (where its Shift-click extends from) and focus
        // row follow the model's, while the view has the focus: moving
        // them moves the focus to the row.
        let focused = v.widget.has_focus() || v.widget.focus_child().is_some();
        let still = || {
            let info = gtk4::ScrollInfo::new();
            info.set_enable_horizontal(false);
            info.set_enable_vertical(false);
            Some(info)
        };
        if focused && mode != TableSelection::None {
            if let Some(anchor) = anchor.filter(|a| *a < count) {
                v.scroll_to(anchor, gtk4::ListScrollFlags::SELECT, still());
            }
        }
        match mode {
            TableSelection::Multiple => {
                let selected = gtk4::Bitset::new_empty();
                for r in &ranges {
                    selected.add_range(r.first, r.count);
                }
                let mask = gtk4::Bitset::new_range(0, count);
                v.selection.set_selection(&selected, &mask);
            }
            TableSelection::Single => {
                if let Some(single) = v.selection.downcast_ref::<gtk4::SingleSelection>() {
                    let at = ranges
                        .first()
                        .map_or(gtk4::INVALID_LIST_POSITION, |r| r.first);
                    if single.selected() != at {
                        single.set_selected(at);
                    }
                }
            }
            _ => {}
        }
        if focused {
            if let Some(lead) = lead.filter(|l| *l < count) {
                v.scroll_to(lead, gtk4::ListScrollFlags::FOCUS, still());
            }
        }
        self.pushing.set(false);
    }

    // -----------------------------------------------------------------------
    // Positions

    /// The rows GTK has bound and laid out, with their tops from the rows'
    /// viewport's top edge and their heights, by index.
    fn native_rows(&self) -> Vec<(u32, f64, f64, Option<CellView>)> {
        let (header, _) = self.native_rows_area();
        let target: gtk4::Widget = self.scrolled.clone().upcast();
        let mut rows = Vec::new();
        for item in self.rows.live_items() {
            let index = item.index();
            if index == GONE {
                continue;
            }
            let cells = item.cells();
            let Some(first) = cells.first() else { continue };
            let Some(row) = row_widget_of(&item).or_else(|| Some(first.clone())) else {
                continue;
            };
            if !row.is_mapped() || !row.is_child_visible() {
                continue;
            }
            let Some(bounds) = row.compute_bounds(&target) else {
                continue;
            };
            let title = cells
                .iter()
                .filter_map(|c| c.downcast_ref::<CellView>())
                .find(|c| c.shown().column == 0)
                .cloned();
            rows.push((
                index,
                f64::from(bounds.y()) - header,
                f64::from(bounds.height()),
                title,
            ));
        }
        rows.sort_by(|a, b| a.1.total_cmp(&b.1));
        rows
    }

    /// The rows' viewport as GTK has it: its width, and its height, GTK's
    /// page.
    fn native_viewport(&self) -> (f64, f64) {
        let (_, height) = self.native_rows_area();
        (f64::from(self.scrolled.width()), height)
    }

    /// Where the rows' viewport is in the scrolled window: its top edge
    /// and its height. Below the header, inside the view's border (a
    /// look's `border_width` is the view's CSS border, on every side
    /// alike), as tall as GTK's page.
    pub(super) fn native_rows_area(&self) -> (f64, f64) {
        let target: gtk4::Widget = self.scrolled.clone().upcast();
        let header = self.native_header_height();
        let page = self.scrolled.vadjustment().page_size();
        let view = self.view.borrow();
        let bounds = view.as_ref().and_then(|v| v.widget.compute_bounds(&target));
        let Some(bounds) = bounds.filter(|_| page > 0.0) else {
            let h = f64::from(self.scrolled.height());
            return (header, (h - header).max(0.0));
        };
        let border = ((f64::from(bounds.height()) - header - page) / 2.0).max(0.0);
        (f64::from(bounds.y()) + border + header, page)
    }

    /// The topmost row in GTK's viewport and its distance from the top
    /// edge.
    fn native_top(&self) -> Option<(u32, f64)> {
        self.native_rows()
            .into_iter()
            .find(|(_, y, h, _)| y + h > 0.5)
            .map(|(i, y, _, _)| (i, y))
    }

    /// GTK laid the rows out: the model's viewport follows GTK's, and its
    /// offset follows GTK's scroll position through the anchor, unless the
    /// model's moved since and GTK is being brought to it.
    fn sync_from_native(&self) {
        if self.view.borrow().is_none() || !self.scrolled.is_mapped() {
            return;
        }
        let (w, h) = self.native_viewport();
        if h <= 0.0 {
            return;
        }
        {
            let mut inner = self.inner.borrow_mut();
            let before = (inner.state.viewport(), inner.state.offset());
            inner.state.set_viewport(w, h);
            if (inner.state.viewport(), inner.state.offset()) != before {
                inner.touched();
            }
        }
        if self.inner.borrow().push_tries > 0 {
            self.push_scroll();
            return;
        }
        let Some((row, distance)) = self.native_top() else {
            return;
        };
        let mut inner = self.inner.borrow_mut();
        if row >= inner.state.count {
            return;
        }
        let offset = inner.state.top_of(row) - distance;
        if (offset - inner.state.offset()).abs() > 0.25 {
            inner.state.scroll_to_offset(offset);
            inner.touched();
        }
    }

    /// Move GTK's scroll position to the model's, through its anchor: the
    /// model's topmost row at its distance from the top edge.
    fn push_scroll(&self) {
        let target = {
            let mut inner = self.inner.borrow_mut();
            if inner.push_tries == 0 {
                return;
            }
            inner.push_tries -= 1;
            inner
                .state
                .visible()
                .map(|r| (r.first, inner.state.top_of(r.first) - inner.state.offset()))
        };
        let Some((row, distance)) = target else {
            self.inner.borrow_mut().push_tries = 0;
            return;
        };
        let native = self
            .native_rows()
            .into_iter()
            .find(|(i, ..)| *i == row)
            .map(|(_, y, _, _)| y);
        let adj = self.scrolled.vadjustment();
        let waiting = self
            .inner
            .borrow()
            .pushed
            .is_some_and(|(r, y, value)| r == row && y == native && value == adj.value());
        if waiting {
            // Not allocated since: this pass waits (once), and the try is
            // not spent.
            let mut inner = self.inner.borrow_mut();
            inner.push_tries += 1;
            inner.pushed = None;
            return;
        }
        let view = self.view.borrow();
        let Some(v) = view.as_ref() else { return };
        self.pushing.set(true);
        match native {
            Some(y) => {
                let delta = y - distance;
                if delta.abs() <= 0.5 {
                    let mut inner = self.inner.borrow_mut();
                    inner.push_tries = 0;
                    inner.pushed = None;
                } else {
                    let before = adj.value();
                    adj.set_value(before + delta);
                    let mut inner = self.inner.borrow_mut();
                    if (adj.value() - before).abs() < 0.25 {
                        // GTK can go no further: its position stands.
                        inner.push_tries = 0;
                        inner.pushed = None;
                    } else {
                        inner.pushed = Some((row, native, adj.value()));
                    }
                }
            }
            None => {
                v.scroll_to(row, gtk4::ListScrollFlags::NONE, None);
                self.inner.borrow_mut().pushed = Some((row, None, adj.value()));
            }
        }
        self.pushing.set(false);
    }

    /// Follow GTK's adjustments: a scroll that is not the backend's is the
    /// user's, and the model follows it at the next layout.
    fn watch_scroll(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.scrolled.vadjustment().connect_value_changed(move |_| {
            if let Some(table) = weak.upgrade() {
                if !table.pushing.get() {
                    let mut inner = table.inner.borrow_mut();
                    if !inner.model_moved {
                        inner.push_tries = 0;
                    }
                    inner.touched();
                }
            }
        });
        let weak = Rc::downgrade(self);
        self.scrolled
            .hadjustment()
            .connect_value_changed(move |adj| {
                if let Some(table) = weak.upgrade() {
                    let mut inner = table.inner.borrow_mut();
                    inner.state.scroll_sideways_to(adj.value());
                    inner.touched();
                }
            });
    }

    // -----------------------------------------------------------------------
    // Hosts

    /// The host for `key`, made on its first hosted widget.
    pub(crate) fn host(&self, key: CellKey) -> Canvas {
        let mut inner = self.inner.borrow_mut();
        let host = inner.hosts.entry(key).or_insert_with(|| {
            let host = HostLayer::default();
            self.clip
                .canvas()
                .put(&host, Rect::new(0.0, AWAY, 0.0, 0.0));
            host
        });
        host.canvas().clone()
    }

    /// What the cells host, in reading order: by row, then by column. Rows
    /// out of view count too, as a field there keeps the focus, unless only
    /// those `in_view`, if only in part, are asked for.
    pub(crate) fn hosts_in_order(&self, in_view: bool) -> Vec<Canvas> {
        let inner = self.inner.borrow();
        let view = inner.state.visible();
        let shown = |row| {
            let at = inner.state.index_of(row);
            at.zip(view)
                .is_some_and(|(at, view)| at >= view.first && at - view.first < view.count)
        };
        let mut hosts: Vec<_> = inner.hosts.iter().collect();
        hosts.retain(|(key, _)| !in_view || shown(key.row));
        hosts.sort_by_key(|(key, _)| {
            let (row, column) = (key.row, key.column);
            let at = (inner.state.index_of(row), inner.state.column_at(column));
            (at, key.mount)
        });
        hosts.into_iter().map(|(_, h)| h.canvas().clone()).collect()
    }

    /// The rows' point at the table's top-left corner (`NativeGeometry`):
    /// how far they are scrolled, less the header above them.
    pub(crate) fn scroll_offset(&self) -> (f32, f32) {
        let inner = self.inner.borrow();
        let down = inner.state.offset() - self.header_height_with(&inner);
        (inner.state.sideways() as f32, down as f32)
    }

    /// Place each host at its cell's bounds in the rows' area, or away if
    /// its row is not in view; drop the hosts left empty.
    fn place_hosts(&self) {
        let hosts: Vec<(CellKey, HostLayer)> = {
            let inner = self.inner.borrow();
            inner.hosts.iter().map(|(k, h)| (*k, h.clone())).collect()
        };
        if hosts.is_empty() {
            return;
        }
        let target: gtk4::Widget = self.clip.clone().upcast();
        let mut came_or_went = false;
        for (key, host) in hosts {
            if host.first_child().is_none() {
                self.clip.canvas().remove(&host);
                self.inner.borrow_mut().hosts.remove(&key);
                continue;
            }
            let (index, col) = {
                let inner = self.inner.borrow();
                (
                    inner.state.index_of(key.row),
                    inner.state.column_at(key.column),
                )
            };
            let bounds = index
                .zip(col)
                .and_then(|(index, col)| {
                    let item = self.rows.live(index)?;
                    item.cells().into_iter().find(|c| {
                        c.downcast_ref::<CellView>()
                            .is_some_and(|c| c.shown().column == col && c.shown().index == index)
                    })
                })
                .filter(|cell| cell.is_mapped())
                .and_then(|cell| {
                    let hosted = cell
                        .downcast_ref::<CellView>()
                        .and_then(|c| c.shown().cell.as_ref().and_then(|c| c.hosted));
                    Some((cell.compute_bounds(&target)?, hosted))
                });
            let pad = self.inner.borrow().paint.as_ref().map_or(0.0, |p| p.pad) as f32;
            let frame = match bounds {
                // After the cell's text: the host's own size at the cell's
                // trailing edge, centred on the row (as the composed row
                // places its accessory).
                Some((b, Some(h))) if h.placement != HostedPlacement::Fill => Rect::new(
                    b.x() + b.width() - pad - h.width,
                    b.y() + ((b.height() - h.height) / 2.0).round(),
                    h.width,
                    h.height,
                ),
                Some((b, _)) => Rect::new(b.x(), b.y(), b.width(), b.height()),
                None => {
                    let old = self.clip.canvas().frame_of(&host).unwrap_or_default();
                    Rect::new(old.x, AWAY, old.width, old.height)
                }
            };
            let old = self.clip.canvas().frame_of(&host);
            if old != Some(frame) {
                came_or_went |= old.is_none_or(|old| (old.y == AWAY) != (frame.y == AWAY));
                self.clip.canvas().set_frame(&host, frame);
            }
        }
        if let Some(shared) = self.shared() {
            super::ring::scrolled(&shared);
            // A row's default button is one while the row is in view.
            if came_or_went {
                shared.defaults_dirty.set(true);
                super::keys::refresh_defaults(&shared);
            }
        }
    }

    /// A press on a hosted slider holds its row while the pointer has it
    /// (`RowHeld`, `WAVE6.md` §2.1, "Hosted cells"): the press holds it,
    /// and the release lets go, wherever the row is by then. Seen in the
    /// capture phase, before the slider's own gestures, which claim the
    /// drag.
    fn watch_host_drags(self: &Rc<Self>) {
        let legacy = gtk4::EventControllerLegacy::new();
        legacy.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        legacy.connect_event(move |controller, event| {
            let Some(table) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            match event.event_type() {
                gtk4::gdk::EventType::ButtonPress | gtk4::gdk::EventType::TouchBegin => {
                    if let (Some((x, y)), Some(widget)) = (event.position(), controller.widget()) {
                        table.host_pressed(&widget, x, y);
                    }
                }
                gtk4::gdk::EventType::ButtonRelease => {
                    table.host_released(event);
                    table.released(controller.widget(), event);
                }
                gtk4::gdk::EventType::TouchEnd => {
                    table.host_released(event);
                    table.released(controller.widget(), event);
                }
                gtk4::gdk::EventType::TouchCancel => {
                    table.host_released(event);
                    drop(table.let_go(event));
                }
                _ => {}
            }
            glib::Propagation::Proceed
        });
        self.root.add_controller(legacy);
    }

    /// What takes the pointer at `(x, y)` in the window's surface
    /// coordinates, and that point in the table's.
    fn picked_at(
        &self,
        widget: &gtk4::Widget,
        x: f64,
        y: f64,
    ) -> Option<(gtk4::Widget, gtk4::graphene::Point)> {
        let native = widget.native()?;
        let (dx, dy) = native.surface_transform();
        let at = gtk4::graphene::Point::new((x - dx) as f32, (y - dy) as f32);
        let local = native.compute_point(&self.root, &at)?;
        let picked = self.root.pick(
            f64::from(local.x()),
            f64::from(local.y()),
            gtk4::PickFlags::DEFAULT,
        )?;
        Some((picked, local))
    }

    /// A press at `(x, y)` in the window's surface coordinates.
    fn host_pressed(&self, widget: &gtk4::Widget, x: f64, y: f64) {
        let Some(shared) = self.shared() else { return };
        let Some((picked, _)) = self.picked_at(widget, x, y) else {
            return;
        };
        let key = {
            let inner = self.inner.borrow();
            std::iter::successors(Some(picked.clone()), |w| w.parent())
                .take_while(|w| w != self.root.upcast_ref::<gtk4::Widget>())
                .find_map(|w| {
                    inner
                        .hosts
                        .iter()
                        .find(|(_, h)| h.upcast_ref::<gtk4::Widget>() == &w)
                        .map(|(k, _)| *k)
                })
        };
        let Some(key) = key else { return };
        let slider = {
            let state = shared.state.borrow();
            super::focus::widget_for(&state, &picked).filter(|id| {
                let entry = state.widgets.get(id);
                entry.is_some_and(|e| e.kind == aluminium_core::protocol::WidgetKind::Slider)
            })
        };
        let Some(slider) = slider else { return };
        if self
            .inner
            .borrow()
            .dragged
            .iter()
            .any(|(_, s)| *s == slider)
        {
            return;
        }
        let input = shared.held.input(&picked);
        self.inner.borrow_mut().dragged.push((input, slider));
        let began = shared
            .tables
            .borrow_mut()
            .drags
            .begin(slider, self.id, key.row);
        if let Some(event) = began {
            super::dispatch(&shared, event);
        }
    }

    /// The slider that the button or the finger of `event` held is let go.
    fn host_released(&self, event: &gtk4::gdk::Event) {
        let Some(shared) = self.shared() else { return };
        let its: Vec<WidgetId> = {
            let dragged = &mut self.inner.borrow_mut().dragged;
            let its = dragged.extract_if(.., |(input, _)| input.is_of(event));
            its.map(|(_, slider)| slider).collect()
        };
        for slider in its {
            let ended = shared.tables.borrow_mut().drags.end(slider);
            if let Some(event) = ended {
                super::dispatch(&shared, event);
            }
        }
    }

    // -----------------------------------------------------------------------
    // Input

    fn connect_input(self: &Rc<Self>, view: &gtk4::Widget) {
        let click = gtk4::GestureClick::new();
        click.set_button(0);
        click.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        click.connect_pressed(move |gesture, count, x, y| {
            if let Some(table) = weak.upgrade() {
                table.pressed(gesture, count as u32, x, y);
            }
        });
        view.add_controller(click);
        // The menu of the row under a finger, as of a secondary click's.
        let press = gtk4::GestureLongPress::new();
        press.set_touch_only(true);
        press.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        press.connect_pressed(move |gesture, x, y| {
            let table = weak.upgrade();
            let menu = |t: &Rc<Self>| super::props::has_context_menu(t.root.upcast_ref());
            if let Some(table) = table.filter(menu) {
                gesture.set_state(gtk4::EventSequenceState::Claimed);
                table.inner.borrow_mut().held = None;
                table.ask_for_menu(x, y);
            }
        });
        view.add_controller(press);
    }

    /// Ask the core for the menu of the row at `(x, y)` of the view.
    fn ask_for_menu(&self, x: f64, y: f64) {
        let Some(shared) = self.shared() else { return };
        let index = self.row_at(x, y);
        let view = view_widget(self);
        let (revision, row) = {
            let inner = self.inner.borrow();
            (
                inner.state.revision,
                index.map(|i| RowRef::new(i, inner.state.row(i).map(|r| r.id))),
            )
        };
        let point = view
            .compute_point(&self.root, &gtk4::graphene::Point::new(x as f32, y as f32))
            .unwrap_or_else(|| gtk4::graphene::Point::new(x as f32, y as f32));
        let focused = view.has_focus() || view.focus_child().is_some();
        self.inner.borrow_mut().focus_before_menu = Some(focused);
        super::dispatch(
            &shared,
            Event::RowMenuRequested {
                id: self.id,
                revision,
                row,
                x: point.x(),
                y: point.y(),
            },
        );
    }

    /// The row under `(x, y)` in the view's coordinates: its index, if a
    /// row is there.
    fn row_at(&self, x: f64, y: f64) -> Option<u32> {
        let view = self.view.borrow().as_ref()?.widget.clone();
        let picked = view.pick(x, y, gtk4::PickFlags::DEFAULT)?;
        let cell = std::iter::successors(Some(picked), |w| w.parent())
            .take_while(|w| *w != view)
            .find_map(|w| w.downcast::<CellView>().ok())
            .or_else(|| {
                // Between a column view's cells (or on a row's padding):
                // the row widget, and its first cell.
                let w = view.pick(x, y, gtk4::PickFlags::DEFAULT)?;
                let row = std::iter::successors(Some(w), |w| w.parent())
                    .take_while(|w| *w != view)
                    .find(|w| w.css_name() == "row")?;
                first_cell(&row)
            })?;
        let index = cell.shown().index;
        (index != GONE).then_some(index)
    }

    /// A press on the view, before GTK's own handlers: the row it is on is
    /// remembered first (any handler may edit the rows), the table takes
    /// the focus, and a press on a row that does not select is reported.
    fn pressed(self: &Rc<Self>, gesture: &gtk4::GestureClick, count: u32, x: f64, y: f64) {
        let Some(shared) = self.shared() else { return };
        self.inner.borrow_mut().held = None;
        let button = gesture.current_button();
        let modifiers = super::pointer::modifiers(gesture.current_event_state());
        let index = self.row_at(x, y);
        let view = view_widget(self);
        if button == gtk4::gdk::BUTTON_SECONDARY {
            self.ask_for_menu(x, y);
            return;
        }
        if button != gtk4::gdk::BUTTON_PRIMARY {
            return;
        }
        let count = self.inner.borrow_mut().state.click_of(index, count);
        let Some(index) = index else {
            if !(view.has_focus() || view.focus_child().is_some()) {
                view.grab_focus();
            }
            return;
        };
        let (disabled, selects) = {
            let mut inner = self.inner.borrow_mut();
            let press = Press {
                index,
                count,
                modifiers,
                offset: inner.state.offset(),
                input: shared.held.input(self.root.upcast_ref()),
            };
            let disabled = inner.state.row(index).is_some_and(|r| !r.enabled);
            inner.press = Some(press.clone());
            inner.held = Some(press);
            inner.clicked_lead = Some(index);
            (disabled, inner.state.selects())
        };
        if !(view.has_focus() || view.focus_child().is_some()) {
            view.grab_focus();
        }
        // GTK selects nothing for a row that does not select (or is
        // disabled, and so not selectable): reported as a plain click is,
        // and the core answers.
        if selects == TableSelection::None || (disabled && modifiers.is_empty()) {
            let event =
                self.inner
                    .borrow_mut()
                    .state
                    .native_selection(self.id, vec![], Some(index), false);
            let event = match (event, disabled && selects != TableSelection::None) {
                (
                    Event::RowSelectionChanged {
                        id, revision, lead, ..
                    },
                    true,
                ) => Event::RowSelectionChanged {
                    id,
                    revision,
                    ranges: RowRange::new(index, 1).into_iter().collect(),
                    lead,
                },
                (e, _) => e,
            };
            super::dispatch(&shared, event);
        }
    }

    /// The press on a row that `event`, a release, is of: held no more. (GTK
    /// follows one finger at a time; another comes and goes meanwhile.)
    fn let_go(&self, event: &gtk4::gdk::Event) -> Option<Press> {
        let held = &mut self.inner.borrow_mut().held;
        held.take_if(|press| press.input.is_of(event))
    }

    /// The primary button, or the finger, was let go. On the row that was
    /// pressed it is a click, and activates the row if the model says this
    /// click does.
    fn released(self: &Rc<Self>, widget: Option<gtk4::Widget>, event: &gtk4::gdk::Event) {
        let Some(press) = self.let_go(event) else {
            return;
        };
        let row = widget.zip(event.position()).and_then(|(widget, (x, y))| {
            let (picked, at) = self.picked_at(&widget, x, y)?;
            let view = view_widget(self);
            // Not a hosted view over the row.
            if picked != view && !picked.is_ancestor(&view) {
                return None;
            }
            let at = self.root.compute_point(&view, &at)?;
            self.row_at(f64::from(at.x()), f64::from(at.y()))
        });
        let activation = {
            let inner = self.inner.borrow();
            let state = &inner.state;
            // A finger that scrolls takes its row along.
            let scrolled = event.event_type() == gtk4::gdk::EventType::TouchEnd
                && state.offset() != press.offset;
            let click = state.released_on(row) && !scrolled;
            row.filter(|_| click && state.click_activates(press.modifiers, press.count))
                .map(|index| Event::RowsActivated {
                    id: self.id,
                    revision: state.revision,
                    targets: ActivationTargets::Row(RowRef::new(
                        index,
                        state.row(index).map(|r| r.id),
                    )),
                })
        };
        let Some(activation) = activation else { return };
        // Once GTK has handled the release.
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            let Some(table) = weak.upgrade() else { return };
            let Some(shared) = table.shared() else { return };
            let stays = table.inner.borrow().state.clicked_now().is_some();
            if stays && !press.input.is_over() {
                super::dispatch(&shared, activation);
            }
        });
    }

    /// GTK's selection changed: a click or a drag the user made, reported.
    fn native_selection_changed(self: &Rc<Self>, selection: &gtk4::SelectionModel) {
        if self.pushing.get() {
            return;
        }
        let Some(shared) = self.shared() else { return };
        if shared.suppress.get() {
            return;
        }
        if super::refuse::widget_refused(&shared, self.id) {
            // Not inside GTK's own change.
            let weak = Rc::downgrade(self);
            glib::idle_add_local_once(move || {
                if let Some(table) = weak.upgrade() {
                    table.inner.borrow_mut().pending.selection = true;
                    table.flush();
                }
            });
            return;
        }
        let set = selection.selection();
        let ranges = bitset_ranges(&set);
        let event = {
            let mut inner = self.inner.borrow_mut();
            let press = inner.press.take();
            // A change with no press of its own (a drag goes on) leaves the
            // anchor, as GTK leaves its own.
            let extends = press
                .as_ref()
                .is_none_or(|p| p.modifiers.contains(Modifiers::SHIFT));
            let lead = press
                .map(|p| p.index)
                .or(inner.clicked_lead)
                .or_else(|| ranges.last().map(|r| r.first + r.count - 1));
            inner.touched();
            inner.state.native_selection(self.id, ranges, lead, extends)
        };
        super::dispatch(&shared, event);
    }

    /// A header was clicked: GTK's sorter changed. Reported; the mark is
    /// the model's again until the core answers.
    fn native_sort_changed(self: &Rc<Self>, sorter: &gtk4::Sorter) {
        if self.pushing.get() {
            return;
        }
        let Some(shared) = self.shared() else { return };
        let Some(sorter) = sorter.downcast_ref::<gtk4::ColumnViewSorter>() else {
            return;
        };
        let column = sorter.primary_sort_column();
        let id = {
            let view = self.view.borrow();
            view.as_ref()
                .and_then(|v| v.columns.as_ref())
                .and_then(|cols| {
                    cols.iter()
                        .find(|(_, c)| Some(c) == column.as_ref())
                        .map(|(id, _)| *id)
                })
        };
        // The mark goes back to the model's; the core's answer moves it.
        self.inner.borrow_mut().pending.columns = true;
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(table) = weak.upgrade() {
                table.inner.borrow_mut().pending.columns = true;
                table.flush();
            }
        });
        if let Some(column) = id {
            super::dispatch(
                &shared,
                Event::SortRequested {
                    id: self.id,
                    column,
                },
            );
        }
    }

    /// The user dragged a column's edge.
    fn native_column_resized(&self, column: ColumnId, width: i32) {
        if self.pushing.get() || width < 0 {
            return;
        }
        let Some(shared) = self.shared() else { return };
        let same = self
            .inner
            .borrow()
            .state
            .model
            .as_ref()
            .and_then(|m| {
                let at = m.columns.iter().position(|c| c.id == column)?;
                Some(whole_widths(&m.columns)[at] == width)
            })
            .unwrap_or(false);
        if !same {
            super::dispatch(
                &shared,
                Event::ColumnResized {
                    id: self.id,
                    column,
                    width: width as f32,
                },
            );
        }
    }

    /// The columns, as GTK has them in its view; `None` in a list.
    fn native_order(&self) -> Option<Vec<ColumnId>> {
        let view = self.view.borrow();
        let v = view.as_ref()?;
        let (shown, ours) = (v.column_view()?.columns(), v.columns.as_ref()?);
        let shown = (0..shown.n_items()).filter_map(|i| shown.item(i));
        let id = |shown: glib::Object| {
            let mut ours = ours.iter();
            ours.find(|(_, c)| c.upcast_ref::<glib::Object>() == &shown)
                .map(|(id, _)| *id)
        };
        shown.map(id).collect()
    }

    /// The columns' order in the model.
    fn model_order(&self) -> Vec<ColumnId> {
        let inner = self.inner.borrow();
        let model = inner.state.model.as_ref();
        model.map_or_else(Vec::new, |m| m.columns.iter().map(|c| c.id).collect())
    }

    /// The user dragged a column to another place. Whether that counts is
    /// settled here: a drag that a modal surface ended puts the column down
    /// where it is, and that does not.
    fn native_columns_moved(self: &Rc<Self>) {
        if self.pushing.get() {
            return;
        }
        let Some(shared) = self.shared() else { return };
        let Some(shown) = self.native_order() else {
            return;
        };
        let model = self.model_order();
        let moved = dragged_column(&model, &shown);
        let moved = moved.filter(|_| !super::refuse::widget_refused(&shared, self.id));
        // Once GTK is done: the answer builds the columns anew, and it is in
        // the middle of moving one.
        let weak = Rc::downgrade(self);
        let input = shared.held.input(self.root.upcast_ref());
        glib::idle_add_local_once(move || {
            let Some(table) = weak.upgrade() else { return };
            let Some(shared) = table.shared() else { return };
            table.inner.borrow_mut().pending.columns = true;
            let moved = moved.filter(|_| !input.is_over());
            // Not if the app has other columns by now.
            let still = table.model_order() == model;
            if let Some((column, to)) = moved.filter(|_| still) {
                let id = table.id;
                super::dispatch(&shared, Event::ColumnMoved { id, column, to });
            }
            table.flush();
        });
    }

    /// A context menu opened from the table: when it closes, the focus
    /// comes back to the table if it was there (GTK moves it to the
    /// window's first focusable widget as a popover closes).
    fn watch_menu(self: &Rc<Self>, shared: &Rc<Shared>) {
        let Some(context) = super::menu::shown_context(shared) else {
            return;
        };
        if context.widget != self.id {
            return;
        }
        let back = {
            let mut inner = self.inner.borrow_mut();
            if inner.menu_watched == Some(context.opening) {
                return;
            }
            inner.menu_watched = Some(context.opening);
            inner.focus_before_menu.take().unwrap_or(true)
        };
        if !back {
            return;
        }
        // GTK moves the focus out of the hiding popover first and only
        // then emits `closed`: here the table takes it back (as the cell
        // grid does). The chosen item's action runs later, from the menu's
        // idle, so an item that moves the focus still does.
        let weak = Rc::downgrade(self);
        let handler: Rc<Cell<Option<glib::SignalHandlerId>>> = Rc::default();
        let slot = handler.clone();
        let id = context.popover().connect_closed(move |popover| {
            if let Some(id) = slot.take() {
                popover.disconnect(id);
            }
            let Some(table) = weak.upgrade() else { return };
            let view = view_widget(&table);
            if view.is_mapped() && view.is_sensitive() {
                view.grab_focus();
            }
        });
        handler.set(Some(id));
    }
}

// ---------------------------------------------------------------------------
// Keys

/// A key pressed while table `id` has the focus (`WAVE6.md` §3.5), in the
/// window's dispatch, before GTK's list sees it. True: the table took it;
/// false: the window's dispatch goes on (Return to the default button,
/// Escape to the cancel button).
pub(crate) fn key(shared: &Rc<Shared>, id: WidgetId, key: Key, modifiers: Modifiers) -> bool {
    let Some(table) = get(shared, id) else {
        return false;
    };
    if !table.root.is_sensitive() {
        return true;
    }
    let now = glib::monotonic_time() as u64 / 1000;
    let outcome = table
        .inner
        .borrow_mut()
        .state
        .key(id, key, modifiers, now, 40.0);
    match outcome {
        KeyOutcome::Send(event) => {
            if matches!(event, Event::RowsActivated { .. }) {
                table.inner.borrow_mut().state.forget_clicked();
            }
            super::dispatch(shared, event);
            true
        }
        KeyOutcome::ScrollSideways(by) => {
            let adj = table.scrolled.hadjustment();
            adj.set_value(adj.value() + by);
            true
        }
        KeyOutcome::Pass => match key {
            // Not GTK's either: its list would move its own selection.
            Key::ArrowUp
            | Key::ArrowDown
            | Key::ArrowLeft
            | Key::ArrowRight
            | Key::Home
            | Key::End
            | Key::PageUp
            | Key::PageDown
            | Key::Space
                if modifiers.is_empty() || modifiers == Modifiers::SHIFT =>
            {
                true
            }
            _ => false,
        },
    }
}

// ---------------------------------------------------------------------------
// The row step

/// The row step (`WAVE6.md` §2.1), after GTK's layout and before the
/// paint, from the frame clock's `layout` signal (`frame` is the clock's
/// frame counter): each table's viewport and offset follow GTK's, then up
/// to `ROW_STEP_ROUNDS` rounds a frame of requests, each reply applied at
/// once and GTK brought up to date after it.
pub(crate) fn step(shared: &Rc<Shared>, frame: i64) {
    if shared.suppress.get() {
        return;
    }
    let budget = {
        let Ok(mut tables) = shared.tables.try_borrow_mut() else {
            return;
        };
        if tables.stepping || tables.by_id.is_empty() {
            return;
        }
        if tables.frame != frame {
            tables.frame = frame;
            tables.rounds = 0;
        }
        tables.stepping = true;
        ROW_STEP_ROUNDS.saturating_sub(tables.rounds)
    };
    let list = all(shared);
    for table in &list {
        table.sync_rows();
        table.sync_from_native();
        table.flush();
    }
    let ids: Vec<WidgetId> = list.iter().map(|t| t.id).collect();
    drop(list);
    let mut used = 0;
    for _ in 0..budget {
        let mut sent_in_round = false;
        for id in &ids {
            if let Some(table) = get(shared, *id) {
                if let Ok(mut inner) = table.inner.try_borrow_mut() {
                    inner.state.begin_round();
                }
            }
        }
        for &id in &ids {
            let mut sent_visible = false;
            loop {
                if shared.quit.get() {
                    break;
                }
                // Looked up again after each reply: it may have destroyed
                // the table (its pending work goes with it).
                let Some(table) = get(shared, id) else { break };
                let request = {
                    let Ok(mut inner) = table.inner.try_borrow_mut() else {
                        break;
                    };
                    let r = inner.state.next_request(id, &mut sent_visible);
                    if r.is_some() {
                        inner.state.sent += 1;
                        inner.touched();
                    }
                    r
                };
                let Some(request) = request else { break };
                sent_in_round = true;
                if let Some(log) = shared.event_log.borrow_mut().as_mut() {
                    log.push(request.clone());
                }
                drop(table);
                let batch = shared.core.handle_event(request);
                if !batch.is_empty() {
                    super::apply(shared, batch);
                }
                let Some(table) = get(shared, id) else { break };
                if let Ok(mut inner) = table.inner.try_borrow_mut() {
                    inner.state.refresh();
                }
                table.flush();
            }
        }
        if !sent_in_round {
            break;
        }
        used += 1;
    }
    for table in all(shared) {
        if let Ok(mut inner) = table.inner.try_borrow_mut() {
            inner.state.end_step();
        }
        table.flush();
        table.sync_rows();
        table.sync_from_native_after_step();
    }
    let mut tables = shared.tables.borrow_mut();
    tables.rounds += used;
    tables.stepping = false;
}

impl Table {
    /// After the step: GTK goes to the model's position if the replies
    /// moved it (a `ScrollToRow`, an edit).
    fn sync_from_native_after_step(&self) {
        if self.inner.borrow().push_tries > 0 {
            self.push_scroll();
        }
    }
}

/// The frame was painted: record what each changed table shows, and the
/// frame's time (`WAVE6.md` §3.8: render duration from the first change to
/// the paint).
pub(crate) fn painted(shared: &Rc<Shared>) {
    let now = Instant::now();
    for table in all(shared) {
        let (dirty, began) = {
            let mut inner = table.inner.borrow_mut();
            inner.model_moved = false;
            (inner.state.dirty, inner.work_began)
        };
        if !dirty || !table.root.is_mapped() {
            continue;
        }
        let (_, viewport) = table.native_viewport();
        let mut frame = PresentedFrame::default();
        for (index, y, h, title) in table.native_rows() {
            if y + h <= 0.0 || y >= viewport {
                continue;
            }
            let (id, title) = match &title {
                Some(cell) => (cell.shown().row, cell.title_text()),
                None => (None, String::new()),
            };
            frame
                .rows
                .push(PresentedRow::new(index, id, y, h as f32, title));
        }
        {
            let mut inner = table.inner.borrow_mut();
            inner.state.push_frame(frame);
            inner.state.dirty = false;
            inner.work_began = None;
        }
        let mut tables = shared.tables.borrow_mut();
        let presented = now.duration_since(tables.started);
        let render = began.map_or(Duration::ZERO, |b| now.duration_since(b));
        if tables.frame_times.len() >= FRAME_TIMES_KEPT {
            tables.frame_times.drain(..FRAME_TIMES_KEPT / 4);
        }
        tables.frame_times.push(FrameTime::new(render, presented));
    }
}

/// The frame times since the driver last asked.
pub(crate) fn take_frame_times(shared: &Shared) -> Vec<FrameTime> {
    std::mem::take(&mut shared.tables.borrow_mut().frame_times)
}

/// After a batch: every table brings GTK up to date (hosts created in it
/// are placed; nothing else is pending usually).
pub(crate) fn after_batch(shared: &Rc<Shared>) {
    for table in all(shared) {
        table.flush();
    }
}

/// After a batch's menus are on screen: a context menu a table asked for
/// gives the focus back to it as it closes.
pub(crate) fn after_menus(shared: &Rc<Shared>) {
    for table in all(shared) {
        table.watch_menu(shared);
    }
}

// ---------------------------------------------------------------------------
// Helpers

/// What assistive technology calls `row`.
fn accessible_name(row: &TableRow) -> String {
    match row.cells.first() {
        Some(cell) if row.label.is_empty() => cell.text.clone(),
        _ => row.label.clone(),
    }
}

/// GTK's row widget around a bound item's cells: the list item widget a
/// list view's cell is in, or a column view's row.
fn row_widget_of(item: &RowItem) -> Option<gtk4::Widget> {
    let cell = item.cells().into_iter().next()?;
    // Only a row in the view (see `sync_rows`): its widget has a
    // parent, which owns it.
    if !cell.is_mapped() {
        return None;
    }
    std::iter::successors(cell.parent(), |w| w.parent()).find(|w| w.css_name() == "row")
}

/// The first cell view inside `row`.
fn first_cell(row: &gtk4::Widget) -> Option<CellView> {
    let mut stack = vec![row.clone()];
    while let Some(w) = stack.pop() {
        if let Ok(cell) = w.clone().downcast::<CellView>() {
            return Some(cell);
        }
        let mut child = w.last_child();
        while let Some(c) = child {
            child = c.prev_sibling();
            stack.push(c);
        }
    }
    None
}

/// The first label inside `widget`.
fn descendant_label(widget: &gtk4::Widget) -> Option<gtk4::Label> {
    let mut stack = vec![widget.clone()];
    while let Some(w) = stack.pop() {
        if let Ok(label) = w.clone().downcast::<gtk4::Label>() {
            return Some(label);
        }
        let mut child = w.last_child();
        while let Some(c) = child {
            child = c.prev_sibling();
            stack.push(c);
        }
    }
    None
}

fn set_class(widget: &impl IsA<gtk4::Widget>, class: &str, on: bool) {
    if on {
        widget.add_css_class(class);
    } else {
        widget.remove_css_class(class);
    }
}

/// A bitset's ranges.
fn bitset_ranges(set: &gtk4::Bitset) -> Vec<RowRange> {
    let mut ranges: Vec<RowRange> = Vec::new();
    let Some((iter, first)) = gtk4::BitsetIter::init_first(set) else {
        return ranges;
    };
    let mut start = first;
    let mut last = first;
    for next in iter {
        if next == last + 1 {
            last = next;
            continue;
        }
        ranges.extend(RowRange::new(start, last - start + 1));
        start = next;
        last = next;
    }
    ranges.extend(RowRange::new(start, last - start + 1));
    ranges
}

/// The columns' widths in GTK's whole pixels: their edges are rounded, not
/// each width, or the columns together would be wider than the table.
pub(super) fn whole_widths(columns: &[aluminium_core::protocol::TableColumnSpec]) -> Vec<i32> {
    let mut edge = 0.0f32;
    let width = |spec: &aluminium_core::protocol::TableColumnSpec| {
        let from = edge.round();
        edge += spec.width.max(0.0);
        (edge.round() - from) as i32
    };
    columns.iter().map(width).collect()
}

#[cfg(test)]
mod width_tests {
    use super::whole_widths;
    use aluminium_core::protocol::{ColumnId, TableColumnSpec};

    fn whole(widths: &[f32]) -> Vec<i32> {
        let spec = |(i, w): (usize, &f32)| TableColumnSpec::new(ColumnId(i as u32), "", *w);
        whole_widths(&widths.iter().enumerate().map(spec).collect::<Vec<_>>())
    }

    #[test]
    fn the_last_columns_edge_is_the_tables() {
        assert_eq!(whole(&[100.5; 4]), [101, 100, 101, 100], "402 in all");
        assert_eq!(whole(&[33.3; 3]).iter().sum::<i32>(), 100);
        assert_eq!(whole(&[100.0, 80.0, 220.0]), [100, 80, 220]);
        assert!(whole(&[]).is_empty());
    }
}

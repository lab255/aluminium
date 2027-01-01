//! What assistive technology has of a table: a data grid or a list, its header, and the
//! rows in view with their cells (`WAVE6.md` §3.6). What it reads and may do is by the
//! rules that every drawn table on Windows has (`aluminium_windows::table_reading`).
//!
//! **No part but the table has an element of XAML's**, so each has a peer that stands by
//! itself under that of the table ([`Peers`]), made as it is asked for. It belongs to its
//! row and not to a place: it goes with the row as others come and go, and is not
//! available any more once the row is gone. The controls in a cell have XAML's own peers,
//! and are found in the cell.
//!
//! **A row that is not in view** can be found and read too. What only a client asks for
//! ([`Table::realize`]) asks the core at once. What XAML asks for itself as well, it may
//! ask in the middle of its layout, where no row can be built: that says what was read
//! last, and the row comes in a turn.
#![allow(non_snake_case)]

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use aluminium_core::protocol::{
    AccessibilityAction, CellKey, ColumnId, Event, Modifiers, RowAlign, RowId, RowRef,
    TableSelection,
};
use aluminium_core::rows::TableState;
use aluminium_windows::table_reading::{self, Amount, RowKey, RowRead, Sought};
use windows_collections::{IIterable, IVector, IVectorView};
use windows_core::{implement_decl, Array, IInspectable, IUnknownImpl, Interface, Ref, HSTRING};
use windows_reference::IReference;

use super::columns;
use super::windows_only::Table;
use crate::bindings::*;
use crate::kinds::Control;
use crate::xaml::compose::{composed, Base};
use crate::xaml::local::OneThread;
use crate::xaml::others::{for_others, hears, raise, raise_children};
use crate::xaml::panel::{
    known_peer, tell_selected, Parts, GONE, INVALID_ARGUMENT, INVALID_OPERATION, NOT_ENABLED,
};
use crate::xaml::Result;

/// So many rows have peers before those out of view are let go of.
const KEPT: usize = 512;

fn gone() -> windows_core::Error {
    GONE.into()
}

/// A frame: left, top, width and height.
type Frame = (f64, f64, f64, f64);

/// A row that has a peer, and what it said last.
struct Line {
    key: Cell<RowKey>,
    said: RefCell<RowRead>,
}

/// What a peer stands for.
#[derive(Clone)]
enum Part {
    Table,
    Row(Rc<Line>),
    Cell(Rc<Line>, ColumnId),
    Header,
    Title(ColumnId),
}

struct RowPeers {
    line: Rc<Line>,
    row: AutomationPeer,
    cells: Vec<(ColumnId, AutomationPeer)>,
}

/// What assistive technology was told of last.
#[derive(Default, PartialEq)]
struct Told {
    revision: u64,
    view: Vec<u32>,
    /// The first row, and how many follow.
    selection: Vec<(u32, u32)>,
    /// The row or the title with the keyboard.
    row: Option<RowKey>,
    title: Option<ColumnId>,
}

/// The peers that a table gave out, but its own.
#[derive(Default)]
pub(super) struct Peers {
    rows: RefCell<Vec<RowPeers>>,
    header: RefCell<Option<AutomationPeer>>,
    titles: RefCell<Vec<(ColumnId, AutomationPeer)>>,
    told: RefCell<Told>,
}

/// The peer of the table itself, whose panel is `owner`.
pub(super) fn of_table(table: &Weak<Table>, owner: &FrameworkElement) -> Result<AutomationPeer> {
    let (peer, base) = Peer::new(table, Part::Table);
    composed(peer, &base, |peer| {
        FrameworkElementAutomationPeer::CreateInstanceWithOwner_compose(owner, peer)
    })?
    .cast()
}

/// The peers of what is in `of`, which has none itself.
fn peers_in(of: &DependencyObject, peers: &mut Vec<AutomationPeer>) -> Result<()> {
    for i in 0..VisualTreeHelper::GetChildrenCount(of)? {
        let child = VisualTreeHelper::GetChild(of, i)?;
        let element = child.cast::<UIElement>()?;
        if element.cast::<IUIElement>()?.Visibility()? != Visibility::Visible {
            continue;
        }
        match FrameworkElementAutomationPeer::CreatePeerForElement(&element) {
            // XAML's controls have one of ours in the place of their own.
            Ok(peer) => {
                let ours = peer.cast::<IAutomationPeer>()?.EventsSource();
                peers.push(ours.unwrap_or(peer));
            }
            Err(_) => peers_in(&child, peers)?,
        }
    }
    Ok(())
}

fn put_in(peer: &AutomationPeer, parent: &AutomationPeer) -> Result<()> {
    peer.cast::<IAutomationPeer>()?.SetParent(parent)
}

fn has((x, y, width, height): Frame, at: (f64, f64)) -> bool {
    (x..x + width).contains(&at.0) && (y..y + height).contains(&at.1)
}

/// What `frame` has in common with `view`.
fn shared(frame: Frame, view: Frame) -> Frame {
    let (left, top) = (frame.0.max(view.0), frame.1.max(view.1));
    let right = (frame.0 + frame.2).min(view.0 + view.2);
    let bottom = (frame.1 + frame.3).min(view.1 + view.3);
    match right > left && bottom > top {
        true => (left, top, right - left, bottom - top),
        false => (0.0, 0.0, 0.0, 0.0),
    }
}

/// The table for its peers.
impl Table {
    /// The peer of the table, which is made if nobody has asked for it yet.
    fn own_peer(&self) -> Result<AutomationPeer> {
        FrameworkElementAutomationPeer::CreatePeerForElement(&self.panel.cast::<UIElement>()?)
    }

    fn part_peer(&self, part: Part) -> Result<AutomationPeer> {
        let table = self.look.table.get().ok_or_else(gone)?;
        let (peer, base) = Peer::new(table, part);
        composed(peer, &base, AutomationPeer::compose)
    }

    /// The state to read. In the middle of a change there is nothing to say.
    fn reading<R>(&self, read: impl FnOnce(&TableState) -> R) -> Result<R> {
        let state = self.state.try_borrow().map_err(|_| gone())?;
        Ok(read(&state))
    }

    fn row_key(&self, index: u32) -> Result<Option<RowKey>> {
        self.reading(|state| RowKey::at(state, index))
    }

    /// The peer of row `key`, as it was given out before if it was.
    fn row_peer(&self, key: RowKey) -> Result<AutomationPeer> {
        let known = self.reading(|state| {
            let is_it = |line: &Line| {
                let was = line.key.get();
                match (was.id, key.id) {
                    (Some(was), Some(id)) => was == id,
                    _ => was.index_in(state) == Some(key.index),
                }
            };
            let rows = self.peers.rows.borrow();
            let known = rows.iter().find(|row| is_it(&row.line))?;
            if key.id.is_some() {
                known.line.key.set(key);
            }
            Some(known.row.clone())
        })?;
        let peer = match known {
            Some(peer) => peer,
            None => {
                let line = Rc::new(Line {
                    key: Cell::new(key),
                    said: RefCell::new(self.reading(|state| RowRead::of(state, key.index))?),
                });
                let row = self.part_peer(Part::Row(line.clone()))?;
                self.let_go()?;
                self.peers.rows.borrow_mut().push(RowPeers {
                    line,
                    row: row.clone(),
                    cells: Vec::new(),
                });
                row
            }
        };
        put_in(&peer, &self.own_peer()?)?;
        Ok(peer)
    }

    /// Which row `peer` is, that was just given out.
    fn line_of(&self, peer: &AutomationPeer) -> Result<Rc<Line>> {
        let rows = self.peers.rows.borrow();
        let of = rows.iter().find(|of| of.row == *peer);
        of.map(|of| of.line.clone()).ok_or_else(gone)
    }

    /// Of a great many rows, those that nobody sees have no peer any more: the next who
    /// asks for one gets a new one.
    fn let_go(&self) -> Result<()> {
        let old = self.reading(|state| {
            let mut rows = self.peers.rows.borrow_mut();
            if rows.len() < KEPT {
                return Vec::new();
            }
            let view = state.rows_in_view();
            let (kept, old) = std::mem::take(&mut *rows).into_iter().partition(|row| {
                let index = row.line.key.get().index_in(state);
                index.is_some_and(|row| view.contains(&row) || state.lead == Some(row))
            });
            *rows = kept;
            old
        })?;
        drop(old);
        Ok(())
    }

    /// The peer of the cell of `line` in `column`.
    fn cell_peer(&self, line: &Rc<Line>, column: ColumnId) -> Result<AutomationPeer> {
        let row = self.row_peer(line.key.get())?;
        let known = {
            let rows = self.peers.rows.borrow();
            let of = rows.iter().find(|of| of.row == row);
            let known = of.map(|of| {
                let cell = of.cells.iter().find(|(is, _)| *is == column);
                (of.line.clone(), cell.map(|(_, peer)| peer.clone()))
            });
            known.ok_or_else(gone)?
        };
        let peer = match known {
            (_, Some(peer)) => peer,
            (line, None) => {
                let peer = self.part_peer(Part::Cell(line, column))?;
                let mut rows = self.peers.rows.borrow_mut();
                if let Some(of) = rows.iter_mut().find(|of| of.row == row) {
                    of.cells.push((column, peer.clone()));
                }
                peer
            }
        };
        put_in(&peer, &row)?;
        Ok(peer)
    }

    fn header_peer(&self) -> Result<AutomationPeer> {
        let known = self.peers.header.borrow().clone();
        let peer = match known {
            Some(peer) => peer,
            None => {
                let peer = self.part_peer(Part::Header)?;
                *self.peers.header.borrow_mut() = Some(peer.clone());
                peer
            }
        };
        put_in(&peer, &self.own_peer()?)?;
        Ok(peer)
    }

    fn title_peer(&self, column: ColumnId) -> Result<AutomationPeer> {
        let known = {
            let titles = self.peers.titles.borrow();
            let known = titles.iter().find(|(is, _)| *is == column);
            known.map(|(_, peer)| peer.clone())
        };
        let peer = match known {
            Some(peer) => peer,
            None => {
                let peer = self.part_peer(Part::Title(column))?;
                let columns = self.column_ids()?;
                let mut titles = self.peers.titles.borrow_mut();
                titles.retain(|(is, _)| columns.contains(is));
                titles.push((column, peer.clone()));
                peer
            }
        };
        put_in(&peer, &self.header_peer()?)?;
        Ok(peer)
    }

    fn column_ids(&self) -> Result<Vec<ColumnId>> {
        self.reading(|state| {
            let columns = state.model.iter().flat_map(|model| &model.columns);
            columns.map(|column| column.id).collect()
        })
    }

    /// The controls in the cells of `line`, or in one of them.
    fn controls_in(&self, line: &Line, column: Option<ColumnId>) -> Result<Vec<AutomationPeer>> {
        let mut peers = Vec::new();
        let Some(row) = line.key.get().id else {
            return Ok(peers);
        };
        let is_in = |cell: ColumnId| column.is_none_or(|column| column == cell);
        for cell in self.cells() {
            if cell.row == row && is_in(cell.column) {
                if let Some(canvas) = self.canvas_of(cell) {
                    peers_in(&canvas.cast()?, &mut peers)?;
                }
            }
        }
        Ok(peers)
    }

    /// What `line` is now, or said last if the row is not held just now.
    fn read_line(&self, line: &Line) -> Result<RowRead> {
        let (read, is_held) = self.reading(|state| {
            let index = line.key.get().index_in(state).ok_or_else(gone)?;
            let is_held = state.row(index).is_some();
            if let Some(key) = RowKey::at(state, index).filter(|_| is_held) {
                line.key.set(key);
            }
            Ok::<_, windows_core::Error>((RowRead::of(state, index), is_held))
        })??;
        if is_held {
            *line.said.borrow_mut() = read.clone();
            return Ok(read);
        }
        self.want(read.index);
        let said = line.said.borrow().clone();
        Ok(RowRead {
            index: read.index,
            selected: read.selected,
            in_view: read.in_view,
            count: read.count,
            ..said
        })
    }

    /// Row `index` is needed: it comes in a turn.
    fn want(&self, index: u32) -> bool {
        let wanted = self.with(|state| {
            let is_missing = index < state.count && state.row(index).is_none();
            if is_missing {
                state.want(index);
            }
            is_missing
        });
        let wanted = wanted == Some(true);
        if let Some(host) = self.host.get().filter(|_| wanted) {
            (host.later)();
        }
        wanted
    }

    /// Ask the core for row `index` now if it is not there.
    fn realize(&self, index: u32) {
        if self.want(index) {
            self.ask_now();
        }
    }

    fn ask_now(&self) {
        if let Some(host) = self.host.get() {
            (host.ask_now)();
        }
    }

    /// [`read_line`](Self::read_line), of a row that is asked for first.
    fn realize_line(&self, line: &Line) -> Result<RowRead> {
        let index = self.reading(|state| line.key.get().index_in(state))?;
        self.realize(index.ok_or_else(gone)?);
        self.read_line(line)
    }

    /// Behind a dialog nothing scrolls. One that is disabled can be read on.
    fn can_scroll(&self) -> Result<()> {
        match self.look.is_reachable() {
            true => Ok(()),
            false => Err(NOT_ENABLED.into()),
        }
    }

    fn can_change(&self) -> Result<()> {
        match self.look.is_enabled() {
            true => Ok(()),
            false => Err(NOT_ENABLED.into()),
        }
    }

    /// Select `line` as a click with `modifiers` does; not if it is as `wanted` already.
    fn choose(&self, line: &Line, modifiers: Modifiers, wanted: Option<bool>) -> Result<()> {
        self.can_change()?;
        let row = self.realize_line(line)?;
        if !row.enabled {
            return Err(NOT_ENABLED.into());
        }
        if let Some(wanted) = wanted {
            let is_multiple = self.reading(table_reading::is_multiple)?;
            let changes = table_reading::changes(row.selected, wanted, is_multiple);
            if !changes.ok_or(windows_core::Error::from(INVALID_OPERATION))? {
                return Ok(());
            }
        }
        let event = self.with(|state| state.click_selection(self.id, row.index, modifiers));
        (self.tell)(event.ok_or_else(gone)?);
        self.changed();
        Ok(())
    }

    /// Press `line`, if the table offers that. The answer does not wait for the app: it is
    /// told when its turn comes ([`Table::told`]), of the row by its id from here on.
    fn press_line(&self, line: &Line) -> Result<()> {
        self.can_change()?;
        if !self.offers(AccessibilityAction::Press) {
            return Err(INVALID_OPERATION.into());
        }
        let row = self.realize_line(line)?;
        if !row.enabled {
            return Err(NOT_ENABLED.into());
        }
        let key = self.row_key(row.index)?.ok_or_else(gone)?;
        // One that is still to come could be another by then.
        if key.id.is_none() {
            return Err(INVALID_OPERATION.into());
        }
        (self.tell)(Event::RowPressed {
            id: self.id,
            revision: self.reading(|state| state.revision)?,
            row: RowRef::new(key.index, key.id),
        });
        Ok(())
    }

    /// The object of row `index`, for the test driver.
    pub(crate) fn peer_of_row(&self, index: u32) -> Result<AutomationPeer> {
        self.row_peer(self.row_key(index)?.ok_or_else(gone)?)
    }

    /// The keyboard goes to `line` ([`table_reading::lead_to`]).
    fn lead_to(&self, line: &Line) -> Result<()> {
        if self.reading(|state| state.selects() == TableSelection::Single)? {
            return self.choose(line, Modifiers::NONE, None);
        }
        let index = self.read_line(line)?.index;
        let event = self.with(|state| table_reading::lead_to(state, self.id, index));
        (self.tell)(event.ok_or_else(gone)?);
        self.changed();
        Ok(())
    }

    /// The keyboard goes to the table, in its rows or on a title.
    fn focus_on(&self, title: Option<usize>) -> Result<()> {
        self.can_change()?;
        let panel = self.panel.cast::<IUIElement>()?;
        panel.Focus(FocusState::Programmatic)?;
        self.focus_head(title)
    }

    /// Where `to` says it is now, from the left and from the top.
    fn go(&self, to: impl FnOnce(&TableState) -> (Option<f64>, Option<f64>)) -> Result<()> {
        self.can_scroll()?;
        self.hear()?;
        let (x, y) = self.reading(to)?;
        self.scroll.stop();
        self.with(|state| {
            x.map(|x| state.scroll_sideways_to(x));
            y.map(|y| state.scroll_to_offset(y));
        });
        self.changed();
        Ok(())
    }

    fn show_line(&self, line: &Line) -> Result<()> {
        self.can_scroll()?;
        self.hear()?;
        let index = self.reading(|state| line.key.get().index_in(state))?;
        let index = index.ok_or_else(gone)?;
        self.scroll.stop();
        self.with(|state| {
            state.scroll_to_row(self.id, index, RowAlign::Nearest);
            state.refresh();
        });
        self.changed();
        Ok(())
    }

    /// The row of `found`, as a client has it.
    fn find(&self, sought: Option<Sought>, after: Option<u32>) -> Result<Option<RowKey>> {
        let Some(sought) = sought else {
            let next = after.map_or(0, |row| row + 1);
            self.realize(next);
            return self.row_key(next);
        };
        let after = match after {
            Some(row) => {
                self.realize(row);
                let id = self.row_key(row)?.and_then(|key| key.id);
                Some(id.ok_or(windows_core::Error::from(INVALID_OPERATION))?)
            }
            None => None,
        };
        let request = self.with(|state| table_reading::seek(state, sought, after));
        let request = request.ok_or_else(gone)?;
        self.ask_now();
        let found = self.reading(|state| table_reading::found(state, request))?;
        // With what is in it.
        if let Some(row) = found {
            self.realize(row.index);
        }
        Ok(found)
    }

    /// Which row or title has the keyboard, if the table has.
    fn keyboard(&self) -> Result<(Option<RowKey>, Option<ColumnId>)> {
        if !self.is_focused.get() {
            return Ok((None, None));
        }
        let title = self.head_focus();
        self.reading(|state| match title {
            Some(title) => {
                let model = state.model.as_ref();
                let column = model.and_then(|model| model.columns.get(title));
                (None, column.map(|column| column.id))
            }
            None => (state.lead.and_then(|lead| RowKey::at(state, lead)), None),
        })
    }

    fn focused_peer(&self) -> Result<Option<AutomationPeer>> {
        match self.keyboard()? {
            (_, Some(title)) => self.title_peer(title).map(Some),
            (Some(row), None) => self.row_peer(row).map(Some),
            (None, None) => Ok(None),
        }
    }

    /// Where `part` is in the table, as far as it shows.
    fn frame_of(&self, part: &Part) -> Result<Frame> {
        let header = self.header();
        self.reading(|state| {
            let (width, height) = state.viewport();
            let sides = |column: ColumnId| {
                let at = state.column_at(column)?;
                let left = state.column_x(column) - state.sideways();
                Some((left, f64::from(state.width_of(at))))
            };
            let row = |line: &Line| {
                let index = line.key.get().index_in(state)?;
                let top = header + state.top_of(index) - state.offset();
                Some((top, f64::from(state.height_of(index))))
            };
            let (head, rows) = ((0.0, 0.0, width, header), (0.0, header, width, height));
            let frame = match part {
                Part::Table => Some((0.0, 0.0, width, header + height)),
                Part::Header => Some(head),
                Part::Title(column) => {
                    sides(*column).map(|(x, wide)| shared((x, 0.0, wide, header), head))
                }
                Part::Row(line) => row(line).map(|(y, high)| shared((0.0, y, width, high), rows)),
                Part::Cell(line, column) => sides(*column)
                    .zip(row(line))
                    .map(|((x, wide), (y, high))| shared((x, y, wide, high), rows)),
            };
            frame.ok_or_else(gone)
        })?
    }

    /// Where the table is in what its window shows, and how many of its pixels are a
    /// point. XAML takes and gives places in pixels here.
    fn origin(&self) -> Result<(Point, f32)> {
        let panel = self.panel.cast::<IUIElement>()?;
        let origin = panel
            .TransformToVisual(None)?
            .TransformPoint(Point::default())?;
        Ok((origin, panel.XamlRoot()?.RasterizationScale()? as f32))
    }

    /// What a client finds at `point` of the window: a control in a cell, a title, or a
    /// row. `None`: the table itself.
    fn peer_at(&self, point: Point) -> Result<Option<AutomationPeer>> {
        let (origin, scale) = self.origin()?;
        let at = (
            f64::from(point.x / scale - origin.x),
            f64::from(point.y / scale - origin.y),
        );
        if !has(self.frame_of(&Part::Table)?, at) {
            return Ok(None);
        }
        if self.is_in_head(at) {
            for column in self.column_ids()? {
                if has(self.frame_of(&Part::Title(column))?, at) {
                    return self.title_peer(column).map(Some);
                }
            }
            return self.header_peer().map(Some);
        }
        // Over the rows, as the pointer finds them.
        for cell in self.cells_in_view().into_iter().rev() {
            let Some(canvas) = self.canvas_of(cell) else {
                continue;
            };
            let mut peers = Vec::new();
            peers_in(&canvas.cast()?, &mut peers)?;
            for peer in peers.into_iter().rev() {
                let peer = peer.cast::<IAutomationPeer>()?;
                let Rect {
                    x,
                    y,
                    width,
                    height,
                } = peer.GetBoundingRectangle()?;
                let frame = (x.into(), y.into(), width.into(), height.into());
                if has(frame, (point.x.into(), point.y.into())) {
                    self.cell_has_controls(cell.row)?;
                    return peer.GetPeerFromPoint(point).map(Some);
                }
            }
        }
        let row = self.reading(|state| {
            let row = state.row_at(at.1 - self.header())?;
            RowKey::at(state, row)
        })?;
        row.map(|row| self.row_peer(row)).transpose()
    }

    /// What the widgets of cell `key` are in: the cell, or its row in a list.
    pub(super) fn peer_around(&self, key: CellKey) -> Result<AutomationPeer> {
        let row = self.reading(|state| RowKey::at(state, state.index_of(key.row)?))?;
        let row = self.row_peer(row.ok_or_else(gone)?)?;
        if !self.reading(table_reading::is_grid)? {
            return Ok(row);
        }
        self.cell_peer(&self.line_of(&row)?, key.column)
    }

    /// The controls in row `row` are to be found from it, by who comes to them first:
    /// it may have got another peer since.
    pub(super) fn cell_has_controls(&self, row: RowId) -> Result<()> {
        for (key, panel) in self.panels_in(row) {
            if let Some(own) = known_peer(&panel) {
                let around = self.peer_around(key)?;
                own.cast::<IAutomationPeer>()?.SetEventsSource(&around)?;
            }
        }
        Ok(())
    }

    fn children(&self, of: &Part) -> Result<Vec<AutomationPeer>> {
        let is_grid = self.reading(table_reading::is_grid)?;
        match of {
            Part::Table => {
                let mut all = Vec::new();
                if self.header() > 0.0 {
                    all.push(self.header_peer()?);
                }
                let rows = self.reading(|state| {
                    let rows = state.rows_in_view().into_iter();
                    rows.filter_map(|row| RowKey::at(state, row))
                        .collect::<Vec<_>>()
                })?;
                for row in rows {
                    all.push(self.row_peer(row)?);
                }
                Ok(all)
            }
            Part::Row(line) if is_grid => {
                let columns = self.column_ids()?.into_iter();
                columns.map(|column| self.cell_peer(line, column)).collect()
            }
            Part::Header => {
                let columns = self.column_ids()?.into_iter();
                columns.map(|column| self.title_peer(column)).collect()
            }
            Part::Title(_) => Ok(Vec::new()),
            Part::Row(line) | Part::Cell(line, _) => {
                let column = match of {
                    Part::Cell(_, column) => Some(*column),
                    _ => None,
                };
                if let Some(row) = line.key.get().id {
                    self.cell_has_controls(row)?;
                }
                self.controls_in(line, column)
            }
        }
    }

    /// It shows something else than before: whoever listens hears of that. What fails
    /// costs that one message: the next change is told as ever.
    pub(super) fn tell_assistive(&self) -> Result<()> {
        let Some(own) = known_peer(&self.panel.cast()?) else {
            return Ok(());
        };
        let (row, title) = self.keyboard()?;
        let (now, lead) = self.reading(|state| {
            let now = Told {
                revision: state.revision,
                view: state.rows_in_view(),
                selection: state.selection.iter().map(|r| (r.first, r.count)).collect(),
                row,
                title,
            };
            (now, state.lead.and_then(|lead| RowKey::at(state, lead)))
        })?;
        let count: u32 = now.selection.iter().map(|(_, count)| count).sum();
        let focused = (now.row.map(|row| row.id), now.title);
        let (rows, selects, moves) = {
            let was = self.peers.told.borrow();
            (
                (was.revision, &was.view) != (now.revision, &now.view),
                was.selection != now.selection,
                (was.row.map(|row| row.id), was.title) != focused,
            )
        };
        *self.peers.told.borrow_mut() = now;
        if rows && hears(AutomationEvents::StructureChanged) {
            raise_children(&own);
        }
        if selects {
            match lead.filter(|_| count == 1) {
                Some(row) => {
                    for_others(self.row_peer(row).map(|row| tell_selected(&row, true)));
                }
                None => raise(&own, AutomationEvents::SelectionPatternOnInvalidated),
            }
        }
        if moves && hears(AutomationEvents::AutomationFocusChanged) {
            if let Some(peer) = self.focused_peer()? {
                raise(&peer, AutomationEvents::AutomationFocusChanged);
            }
        }
        Ok(())
    }
}

implement_decl! {
    #[compose]
    impl Peer as Peer_Impl: [
        IAutomationPeerOverrides,
        IGridProvider,
        ITableProvider,
        ISelectionProvider,
        IScrollProvider,
        IItemContainerProvider,
        ISelectionItemProvider,
        IScrollItemProvider,
        IVirtualizedItemProvider,
        IGridItemProvider,
        ITableItemProvider,
        IInvokeProvider,
    ]
}

struct Peer {
    base: Base,
    table: OneThread<Weak<Table>>,
    part: OneThread<Part>,
}

impl Peer {
    fn new(table: &Weak<Table>, part: Part) -> (Self, Base) {
        let base = Base::new();
        let peer = Self {
            base: base.clone(),
            table: OneThread::new(table.clone()),
            part: OneThread::new(part),
        };
        (peer, base)
    }

    fn base(&self) -> Result<IAutomationPeerOverrides> {
        // SAFETY: called from the object's own methods only.
        unsafe { self.base.get() }
    }

    fn table(&self) -> Result<Rc<Table>> {
        self.table.get().upgrade().ok_or_else(gone)
    }

    /// The row it is, or is in.
    fn line(&self) -> Result<&Rc<Line>> {
        match self.part.get() {
            Part::Row(line) | Part::Cell(line, _) => Ok(line),
            _ => Err(INVALID_OPERATION.into()),
        }
    }

    fn read(&self) -> Result<RowRead> {
        self.table()?.read_line(self.line()?)
    }

    /// `peer` as assistive technology has it.
    fn provider(&self, peer: &AutomationPeer) -> Result<IRawElementProviderSimple> {
        // SAFETY: called from the object's own methods only.
        let own = unsafe { self.base.get::<IAutomationPeerProtected>() }?;
        own.ProviderFromPeer(peer)
    }

    fn providers(&self, peers: &[AutomationPeer]) -> Result<Array<IRawElementProviderSimple>> {
        let all: Result<Vec<_>> = peers.iter().map(|p| self.provider(p).map(Some)).collect();
        Ok(Array::from_slice(&all?))
    }

    fn own_provider(&self) -> Result<IRawElementProviderSimple> {
        self.provider(&self.table()?.own_peer()?)
    }

    /// The title of `column`, and whether the rows can be in its order.
    fn title(&self, column: ColumnId) -> Result<(String, bool)> {
        let title = self.table()?.reading(|state| {
            let column = state.column_at(column)?;
            let column = state.model.as_ref()?.columns.get(column)?;
            Some((column.title.clone(), column.sortable))
        })?;
        title.ok_or_else(gone)
    }
}

impl Peer_Impl {
    fn pattern(&self, of: PatternInterface) -> Result<Option<IInspectable>> {
        use PatternInterface as P;
        let table = self.table()?;
        let is_grid = table.reading(table_reading::is_grid)?;
        let selects = table.reading(|state| state.selects() != TableSelection::None)?;
        let found = match (self.part.get(), of) {
            (Part::Table, P::Selection) => self.to_interface::<ISelectionProvider>().cast(),
            (Part::Table, P::Scroll) => self.to_interface::<IScrollProvider>().cast(),
            (Part::Table, P::ItemContainer) => self.to_interface::<IItemContainerProvider>().cast(),
            (Part::Table, P::Grid) if is_grid => self.to_interface::<IGridProvider>().cast(),
            (Part::Table, P::Table) if is_grid => self.to_interface::<ITableProvider>().cast(),
            (Part::Row(_), P::SelectionItem) if selects => {
                self.to_interface::<ISelectionItemProvider>().cast()
            }
            (Part::Row(line), P::Invoke)
                if table.offers(AccessibilityAction::Press) && table.read_line(line)?.enabled =>
            {
                self.to_interface::<IInvokeProvider>().cast()
            }
            (Part::Row(_), P::ScrollItem) => self.to_interface::<IScrollItemProvider>().cast(),
            (Part::Row(_) | Part::Cell(..), P::VirtualizedItem) => {
                self.to_interface::<IVirtualizedItemProvider>().cast()
            }
            (Part::Cell(..), P::GridItem) => self.to_interface::<IGridItemProvider>().cast(),
            (Part::Cell(..), P::TableItem) => self.to_interface::<ITableItemProvider>().cast(),
            (Part::Title(column), P::Invoke) if self.title(*column)?.1 => {
                self.to_interface::<IInvokeProvider>().cast()
            }
            _ => return Ok(None),
        };
        found.map(Some)
    }
}

/// What the base says for it.
macro_rules! from_the_base {
    ($($name:ident: $what:ty,)*) => {
        $(fn $name(&self) -> Result<$what> {
            self.base()?.$name().map(Into::into)
        })*
    };
}

impl IAutomationPeerOverrides_Impl for Peer_Impl {
    fn GetPatternCore(&self, patternInterface: PatternInterface) -> Result<IInspectable> {
        match self.pattern(patternInterface)? {
            Some(pattern) => Ok(pattern),
            None => self.base()?.GetPatternCore(patternInterface),
        }
    }

    fn GetAutomationControlTypeCore(&self) -> Result<AutomationControlType> {
        use AutomationControlType as T;
        let is_grid = self.table()?.reading(table_reading::is_grid)?;
        Ok(match self.part.get() {
            Part::Table if is_grid => T::DataGrid,
            Part::Table => T::List,
            Part::Row(_) if is_grid => T::DataItem,
            Part::Row(_) => T::ListItem,
            Part::Cell(..) => T::Text,
            Part::Header => T::Header,
            Part::Title(_) => T::HeaderItem,
        })
    }

    fn GetClassNameCore(&self) -> Result<HSTRING> {
        Ok(match self.part.get() {
            Part::Table => "Aluminium.Table",
            Part::Row(_) => "Aluminium.Row",
            Part::Cell(..) => "Aluminium.Cell",
            Part::Header => "Aluminium.Header",
            Part::Title(_) => "Aluminium.HeaderItem",
        }
        .into())
    }

    fn GetNameCore(&self) -> Result<HSTRING> {
        Ok(match self.part.get() {
            Part::Table => self.base()?.GetNameCore()?,
            Part::Header => String::new(),
            Part::Row(_) => self.read()?.name,
            Part::Title(column) => self.title(*column)?.0,
            Part::Cell(_, column) => {
                let at = self.table()?.reading(|state| state.column_at(*column))?;
                let cells = self.read()?.cells;
                let text = cells.into_iter().nth(at.ok_or_else(gone)?);
                text.unwrap_or_default()
            }
        }
        .into())
    }

    fn GetHelpTextCore(&self) -> Result<HSTRING> {
        match self.part.get() {
            Part::Row(_) => Ok(self.read()?.help.into()),
            _ => self.base()?.GetHelpTextCore().map(Into::into),
        }
    }

    fn GetAutomationIdCore(&self) -> Result<HSTRING> {
        match self.part.get() {
            Part::Row(_) => Ok(self.read()?.identifier.into()),
            _ => self.base()?.GetAutomationIdCore().map(Into::into),
        }
    }

    /// Asked for a part before any of its own, so they are in their places.
    fn GetChildrenCore(&self) -> Result<IVector<AutomationPeer>> {
        let children = self.table()?.children(self.part.get())?;
        let children: Vec<_> = children.into_iter().map(Some).collect();
        Ok(children.into())
    }

    fn IsContentElementCore(&self) -> Result<bool> {
        Ok(!matches!(self.part.get(), Part::Header | Part::Title(_)))
    }

    fn IsControlElementCore(&self) -> Result<bool> {
        Ok(true)
    }

    fn GetBoundingRectangleCore(&self) -> Result<Rect> {
        let part = self.part.get();
        if matches!(part, Part::Table) {
            return self.base()?.GetBoundingRectangleCore();
        }
        let table = self.table()?;
        let (x, y, width, height) = table.frame_of(part)?;
        if !(width > 0.0 && height > 0.0) {
            return Ok(Rect::default());
        }
        let (origin, scale) = table.origin()?;
        Ok(Rect {
            x: (origin.x + x as f32) * scale,
            y: (origin.y + y as f32) * scale,
            width: width as f32 * scale,
            height: height as f32 * scale,
        })
    }

    fn GetClickablePointCore(&self) -> Result<Point> {
        let Rect {
            x,
            y,
            width,
            height,
        } = self.GetBoundingRectangleCore()?;
        Ok(Point {
            x: x + width / 2.0,
            y: y + height / 2.0,
        })
    }

    fn HasKeyboardFocusCore(&self) -> Result<bool> {
        let table = self.table()?;
        let (row, title) = table.keyboard()?;
        match self.part.get() {
            Part::Table => self.base()?.HasKeyboardFocusCore(),
            Part::Row(_) => {
                let index = self.read()?.index;
                Ok(row.is_some_and(|row| row.index == index))
            }
            Part::Title(column) => Ok(title == Some(*column)),
            _ => Ok(false),
        }
    }

    fn IsKeyboardFocusableCore(&self) -> Result<bool> {
        let table = self.table()?;
        match self.part.get() {
            Part::Table => self.base()?.IsKeyboardFocusableCore(),
            Part::Row(_) => Ok(table.look.is_enabled() && self.read()?.enabled),
            Part::Title(_) => {
                let takes_keys = table.reading(columns::takes_keys)?;
                Ok(table.look.is_enabled() && takes_keys)
            }
            _ => Ok(false),
        }
    }

    fn IsEnabledCore(&self) -> Result<bool> {
        let can = self.table()?.look.is_enabled();
        Ok(can
            && match self.part.get() {
                Part::Table => self.base()?.IsEnabledCore()?,
                Part::Row(_) | Part::Cell(..) => self.read()?.enabled,
                _ => true,
            })
    }

    fn IsOffscreenCore(&self) -> Result<bool> {
        let part = self.part.get();
        if matches!(part, Part::Table) {
            return self.base()?.IsOffscreenCore();
        }
        let (_, _, width, height) = self.table()?.frame_of(part)?;
        Ok(!(width > 0.0 && height > 0.0))
    }

    fn SetFocusCore(&self) -> Result<()> {
        let table = self.table()?;
        match self.part.get() {
            Part::Table => table.focus_on(None),
            Part::Row(line) => {
                table.realize_line(line)?;
                table.focus_on(None)?;
                table.lead_to(line)
            }
            Part::Title(column) => {
                let takes_keys = table.reading(columns::takes_keys)?;
                let index = table.reading(|state| state.column_at(*column))?;
                match takes_keys {
                    true => table.focus_on(Some(index.ok_or_else(gone)?)),
                    false => Err(INVALID_OPERATION.into()),
                }
            }
            _ => Err(INVALID_OPERATION.into()),
        }
    }

    fn GetPeerFromPointCore(&self, point: &Point) -> Result<AutomationPeer> {
        let own = self.base()?.GetPeerFromPointCore(*point);
        if !matches!(self.part.get(), Part::Table) {
            return own;
        }
        match self.table()?.peer_at(*point)? {
            Some(peer) => Ok(peer),
            None => own,
        }
    }

    fn GetElementFromPointCore(&self, pointInWindowCoordinates: &Point) -> Result<IInspectable> {
        self.base()?
            .GetElementFromPointCore(*pointInWindowCoordinates)
    }

    fn GetFocusedElementCore(&self) -> Result<IInspectable> {
        let focused = match self.part.get() {
            Part::Table => self.table()?.focused_peer()?,
            _ => None,
        };
        match focused {
            Some(peer) => peer.cast(),
            None => self.base()?.GetFocusedElementCore(),
        }
    }

    fn NavigateCore(&self, direction: AutomationNavigationDirection) -> Result<IInspectable> {
        self.base()?.NavigateCore(direction)
    }

    fn GetPositionInSetCore(&self) -> Result<i32> {
        match self.part.get() {
            Part::Row(_) => Ok(self.read()?.index as i32 + 1),
            _ => self.base()?.GetPositionInSetCore(),
        }
    }

    fn GetSizeOfSetCore(&self) -> Result<i32> {
        match self.part.get() {
            Part::Row(_) => Ok(self.read()?.count as i32),
            _ => self.base()?.GetSizeOfSetCore(),
        }
    }

    fn ShowContextMenuCore(&self) -> Result<()> {
        self.base()?.ShowContextMenuCore()
    }

    from_the_base! {
        GetLocalizedControlTypeCore: HSTRING,
        GetLiveSettingCore: AutomationLiveSetting,
        GetAcceleratorKeyCore: HSTRING,
        GetAccessKeyCore: HSTRING,
        GetItemStatusCore: HSTRING,
        GetItemTypeCore: HSTRING,
        GetLabeledByCore: AutomationPeer,
        GetOrientationCore: AutomationOrientation,
        IsPasswordCore: bool,
        IsRequiredForFormCore: bool,
        GetControlledPeersCore: IVectorView<AutomationPeer>,
        GetAnnotationsCore: IVector<AutomationPeerAnnotation>,
        GetLevelCore: i32,
        GetLandmarkTypeCore: AutomationLandmarkType,
        GetLocalizedLandmarkTypeCore: HSTRING,
        IsPeripheralCore: bool,
        IsDataValidForFormCore: bool,
        GetFullDescriptionCore: HSTRING,
        GetDescribedByCore: IIterable<AutomationPeer>,
        GetFlowsToCore: IIterable<AutomationPeer>,
        GetFlowsFromCore: IIterable<AutomationPeer>,
        GetCultureCore: i32,
        GetHeadingLevelCore: AutomationHeadingLevel,
        IsDialogCore: bool,
    }
}

// --- the table ---------------------------------------------------------------------

impl IGridProvider_Impl for Peer_Impl {
    fn ColumnCount(&self) -> Result<i32> {
        Ok(self.table()?.reading(table_reading::columns)? as i32)
    }

    fn RowCount(&self) -> Result<i32> {
        Ok(self.table()?.reading(|state| state.count)? as i32)
    }

    fn GetItem(&self, row: i32, column: i32) -> Result<IRawElementProviderSimple> {
        let invalid = || windows_core::Error::from(INVALID_OPERATION);
        let table = self.table()?;
        let column = usize::try_from(column).map_err(|_| invalid())?;
        let column = table.column_ids()?.get(column).copied();
        let row = u32::try_from(row).map_err(|_| invalid())?;
        let column = column.ok_or_else(invalid)?;
        table.realize(row);
        let key = table.row_key(row)?.ok_or_else(invalid)?;
        let peer = table.row_peer(key)?;
        let line = table.line_of(&peer)?;
        self.provider(&table.cell_peer(&line, column)?)
    }
}

impl ITableProvider_Impl for Peer_Impl {
    fn RowOrColumnMajor(&self) -> Result<RowOrColumnMajor> {
        Ok(RowOrColumnMajor::RowMajor)
    }

    fn GetColumnHeaders(&self) -> Result<Array<IRawElementProviderSimple>> {
        let table = self.table()?;
        match table.header() > 0.0 {
            true => self.providers(&table.children(&Part::Header)?),
            false => Ok(Array::new()),
        }
    }

    fn GetRowHeaders(&self) -> Result<Array<IRawElementProviderSimple>> {
        Ok(Array::new())
    }
}

impl ISelectionProvider_Impl for Peer_Impl {
    fn CanSelectMultiple(&self) -> Result<bool> {
        self.table()?.reading(table_reading::is_multiple)
    }

    fn IsSelectionRequired(&self) -> Result<bool> {
        Ok(false)
    }

    fn GetSelection(&self) -> Result<Array<IRawElementProviderSimple>> {
        let table = self.table()?;
        let rows = table.reading(table_reading::selected)?.into_iter();
        let peers: Result<Vec<_>> = rows.map(|row| table.row_peer(row)).collect();
        self.providers(&peers?)
    }
}

fn amount(of: ScrollAmount) -> Amount {
    match of {
        ScrollAmount::LargeDecrement => Amount::PageBack,
        ScrollAmount::SmallDecrement => Amount::LineBack,
        ScrollAmount::LargeIncrement => Amount::Page,
        ScrollAmount::SmallIncrement => Amount::Line,
        _ => Amount::Nothing,
    }
}

impl IScrollProvider_Impl for Peer_Impl {
    fn HorizontallyScrollable(&self) -> Result<bool> {
        Ok(self.HorizontalScrollPercent()? != table_reading::NO_SCROLL)
    }

    fn HorizontalScrollPercent(&self) -> Result<f64> {
        Ok(self.table()?.reading(table_reading::percent)?.0)
    }

    fn HorizontalViewSize(&self) -> Result<f64> {
        Ok(self.table()?.reading(table_reading::view_size)?.0)
    }

    fn VerticallyScrollable(&self) -> Result<bool> {
        Ok(self.VerticalScrollPercent()? != table_reading::NO_SCROLL)
    }

    fn VerticalScrollPercent(&self) -> Result<f64> {
        Ok(self.table()?.reading(table_reading::percent)?.1)
    }

    fn VerticalViewSize(&self) -> Result<f64> {
        Ok(self.table()?.reading(table_reading::view_size)?.1)
    }

    fn Scroll(&self, horizontalAmount: ScrollAmount, verticalAmount: ScrollAmount) -> Result<()> {
        let (across, down) = (amount(horizontalAmount), amount(verticalAmount));
        let table = self.table()?;
        table.go(|state| table_reading::stepped(state, across, down))
    }

    fn SetScrollPercent(&self, horizontalPercent: f64, verticalPercent: f64) -> Result<()> {
        let table = self.table()?;
        table.go(|state| table_reading::at_percent(state, horizontalPercent, verticalPercent))
    }
}

impl IItemContainerProvider_Impl for Peer_Impl {
    /// A row by its name or its identifier, which the core looks for, after `startAfter`
    /// or from the first one. Without a property, the next row.
    fn FindItemByProperty(
        &self,
        startAfter: Ref<IRawElementProviderSimple>,
        automationProperty: Ref<AutomationProperty>,
        value: Ref<IInspectable>,
    ) -> Result<IRawElementProviderSimple> {
        let invalid = || windows_core::Error::from(INVALID_ARGUMENT);
        let table = self.table()?;
        let after = match startAfter.as_ref() {
            Some(start) => {
                // SAFETY: called from the object's own methods only.
                let own = unsafe { self.base.get::<IAutomationPeerProtected>() }?;
                let start = own.PeerFromProvider(start)?;
                let place = start.cast::<IAutomationPeer>()?.GetPositionInSet()?;
                Some(u32::try_from(place - 1).map_err(|_| invalid())?)
            }
            None => None,
        };
        let sought = match automationProperty.as_ref() {
            Some(property) => {
                let text = value.as_ref().ok_or_else(invalid)?;
                let text = text.cast::<IReference<HSTRING>>().map_err(|_| invalid())?;
                let text = text.Value()?.to_string_lossy();
                Some(match property {
                    p if *p == AutomationElementIdentifiers::NameProperty()? => Sought::Name(text),
                    p if *p == AutomationElementIdentifiers::AutomationIdProperty()? => {
                        Sought::Identifier(text)
                    }
                    _ => return Err(invalid()),
                })
            }
            None => None,
        };
        match table.find(sought, after)? {
            Some(row) => self.provider(&table.row_peer(row)?),
            None => Err(windows_core::Error::empty()),
        }
    }
}

// --- its parts ---------------------------------------------------------------------

impl ISelectionItemProvider_Impl for Peer_Impl {
    fn IsSelected(&self) -> Result<bool> {
        Ok(self.read()?.selected)
    }

    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        self.own_provider()
    }

    fn Select(&self) -> Result<()> {
        (self.table()?).choose(self.line()?, Modifiers::NONE, None)
    }

    fn AddToSelection(&self) -> Result<()> {
        (self.table()?).choose(self.line()?, Modifiers::CONTROL, Some(true))
    }

    fn RemoveFromSelection(&self) -> Result<()> {
        (self.table()?).choose(self.line()?, Modifiers::CONTROL, Some(false))
    }
}

impl IScrollItemProvider_Impl for Peer_Impl {
    fn ScrollIntoView(&self) -> Result<()> {
        self.table()?.show_line(self.line()?)
    }
}

impl IVirtualizedItemProvider_Impl for Peer_Impl {
    /// The row is there, and in view.
    fn Realize(&self) -> Result<()> {
        let (table, line) = (self.table()?, self.line()?);
        table.can_scroll()?;
        table.realize_line(line)?;
        table.show_line(line)
    }
}

impl IGridItemProvider_Impl for Peer_Impl {
    fn Column(&self) -> Result<i32> {
        let Part::Cell(_, column) = self.part.get() else {
            return Err(INVALID_OPERATION.into());
        };
        let at = self.table()?.reading(|state| state.column_at(*column))?;
        Ok(at.ok_or_else(gone)? as i32)
    }

    fn ColumnSpan(&self) -> Result<i32> {
        Ok(1)
    }

    fn ContainingGrid(&self) -> Result<IRawElementProviderSimple> {
        self.own_provider()
    }

    fn Row(&self) -> Result<i32> {
        Ok(self.read()?.index as i32)
    }

    fn RowSpan(&self) -> Result<i32> {
        Ok(1)
    }
}

impl ITableItemProvider_Impl for Peer_Impl {
    fn GetColumnHeaderItems(&self) -> Result<Array<IRawElementProviderSimple>> {
        let table = self.table()?;
        match self.part.get() {
            Part::Cell(_, column) if table.header() > 0.0 => {
                self.providers(&[table.title_peer(*column)?])
            }
            _ => Ok(Array::new()),
        }
    }

    fn GetRowHeaderItems(&self) -> Result<Array<IRawElementProviderSimple>> {
        Ok(Array::new())
    }
}

impl IInvokeProvider_Impl for Peer_Impl {
    /// As a click on the title; of a row, the press that the table offers.
    fn Invoke(&self) -> Result<()> {
        let table = self.table()?;
        let column = match self.part.get() {
            Part::Title(column) => column,
            Part::Row(line) => return table.press_line(line),
            _ => return Err(INVALID_OPERATION.into()),
        };
        table.can_change()?;
        match self.title(*column)?.1 {
            true => {
                table.ask_for_order(*column);
                Ok(())
            }
            false => Err(INVALID_OPERATION.into()),
        }
    }
}

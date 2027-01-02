//! The controls that an app puts in cells. They are widgets of the core's like any
//! other, in a `Canvas` for each cell, in a panel of ours that has assistive technology
//! find the cell around them ([`Around`]). These lie in one layer over the rows and over
//! what scrolls them, so that a control has its presses first. Nothing else is in the
//! layer, and between the controls the pointer finds the rows.
//!
//! What the layer is over does not get what it takes: it hands the wheel on
//! ([`Roller::turn`](crate::kinds::roller::Roller::turn)).
//!
//! **Tab** goes from the rows to the controls of the row that the arrow keys move from,
//! and from the last of them out of the table. If that row is not in view, those of the
//! first one in view that has some are next. In a table where no row has the arrow keys
//! it goes through all that are in view. XAML would go through those of every row that is
//! built, in view or not, so the table says where it goes instead ([`Table::going`]).

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use aluminium_core::protocol::{self, AccessibilityRole, CellKey, RowAlign, RowId};
use windows_core::Interface;

use super::plan::{self, Dress};
use super::windows_only::Table;
use crate::bindings::*;
use crate::kinds::Across;
use crate::xaml::panel::{self, Parts};
use crate::xaml::Result;

/// The widgets of one cell.
struct Host {
    key: CellKey,
    around: UIElement,
    canvas: Canvas,
    /// Where it is in the table.
    at: Cell<(f64, f64)>,
}

/// The panel round the widgets of a cell.
struct Around {
    table: Weak<Table>,
    key: CellKey,
}

impl Parts for Around {
    fn arrange(&self, parts: &UIElementCollection, size: Size) -> Result<()> {
        for part in &**parts {
            part.cast::<IUIElement>()?.Arrange(Rect {
                x: 0.0,
                y: 0.0,
                width: size.width,
                height: size.height,
            })?;
        }
        Ok(())
    }

    fn role(&self) -> AccessibilityRole {
        AccessibilityRole::Group
    }

    fn is_exposed(&self, _name: &str) -> bool {
        false
    }

    fn is_pressable(&self) -> bool {
        false
    }

    fn is_enabled(&self) -> bool {
        true
    }

    fn press(&self) {}

    fn stands_for(&self) -> Option<AutomationPeer> {
        self.table.upgrade()?.peer_around(self.key).ok()
    }
}

pub(super) struct Hosts {
    pub layer: Canvas,
    /// Cuts what is under the header, or outside of the view.
    cut: RectangleGeometry,
    /// As they are in the layer: in reading order, once they have been placed.
    all: RefCell<Vec<Host>>,
}

/// Until the cell is there.
const AWAY: (f64, f64) = (-10_000.0, -10_000.0);

impl Hosts {
    pub fn new() -> Result<Self> {
        let layer = Canvas::new()?;
        let cut = RectangleGeometry::new()?;
        layer.cast::<IUIElement>()?.SetClip(&cut)?;
        Ok(Self {
            layer,
            cut,
            all: RefCell::default(),
        })
    }

    fn list(&self) -> Result<UIElementCollection> {
        self.layer.cast::<IPanel>()?.Children()
    }
}

impl Table {
    /// XAML's list of the widgets in cell `key`, which the core has told of.
    pub(crate) fn cell(&self, key: CellKey) -> Result<UIElementCollection> {
        let known = {
            let all = self.hosts.all.borrow();
            let host = all.iter().find(|host| host.key == key);
            host.map(|host| host.canvas.clone())
        };
        let canvas = match known {
            Some(canvas) => canvas,
            None => {
                let canvas = Canvas::new()?;
                let table = self.look.table.get().cloned().unwrap_or_default();
                let panel = panel::make(Rc::new(Around { table, key }))?;
                let parts = panel.cast::<IPanel>()?.Children()?;
                parts.Append(&canvas.cast::<UIElement>()?)?;
                let around: UIElement = panel.cast()?;
                put(&around, AWAY)?;
                self.hosts.list()?.Append(&around)?;
                self.hosts.all.borrow_mut().push(Host {
                    key,
                    around,
                    canvas: canvas.clone(),
                    at: Cell::new(AWAY),
                });
                self.changed();
                canvas
            }
        };
        canvas.cast::<IPanel>()?.Children()
    }

    /// The last widget of cell `key` is gone.
    pub(crate) fn forget_cell(&self, key: CellKey) -> Result<()> {
        let at = {
            let mut all = self.hosts.all.borrow_mut();
            let at = all.iter().position(|host| host.key == key);
            at.map(|at| (at, all.remove(at)))
        };
        match at {
            Some((at, _host)) => self.hosts.list()?.RemoveAt(at as u32),
            None => Ok(()),
        }
    }

    /// Where the widgets of cell `key` are placed from, in the table, as it shows now.
    pub(crate) fn cell_origin(&self, key: CellKey) -> (f32, f32) {
        let all = self.hosts.all.borrow();
        let host = all.iter().find(|host| host.key == key);
        let (x, y) = host.map_or(AWAY, |host| host.at.get());
        (x as f32, y as f32)
    }

    /// Scroll so far that the widget at `frame` in cell `key` is in view: up and down
    /// its row, if that fits, as Tab does, and sideways the widget, or `part` of it, if
    /// it does not fit. Returns where the cell is then, which shows in a later turn.
    pub(crate) fn show_cell(
        &self,
        key: CellKey,
        frame: &protocol::Rect,
        part: Across,
    ) -> (f32, f32) {
        let dress = self.dress.borrow();
        let Some(dress) = dress.as_ref() else {
            return self.cell_origin(key);
        };
        let mut state = self.state.borrow_mut();
        let Some((across, down)) = plan::to_show(&state, dress, key, frame, part) else {
            drop(state);
            return self.cell_origin(key);
        };
        if down != 0.0 {
            let to = state.offset() + down;
            state.scroll_to_offset(to);
        }
        if across != 0.0 {
            let to = state.sideways() + across;
            state.scroll_sideways_to(to);
        }
        let at = plan::cell_at(&state, dress, key);
        drop(state);
        if (across, down) != (0.0, 0.0) {
            self.scroll.stop();
            self.changed();
        }
        at.map_or_else(|| self.cell_origin(key), |(x, y)| (x as f32, y as f32))
    }

    /// How far its rows are scrolled, from the top of the table.
    pub(crate) fn scrolled_to(&self) -> Option<(f32, f32)> {
        let header = self.header();
        let state = self.state.try_borrow().ok()?;
        Some((state.sideways() as f32, (state.offset() - header) as f32))
    }

    /// The cells with widgets, in reading order.
    pub(crate) fn cells(&self) -> Vec<CellKey> {
        let all = self.hosts.all.borrow();
        all.iter().map(|host| host.key).collect()
    }

    /// What the widgets of cell `key` are in.
    pub(super) fn canvas_of(&self, key: CellKey) -> Option<Canvas> {
        let all = self.hosts.all.borrow();
        let host = all.iter().find(|host| host.key == key);
        host.map(|host| host.canvas.clone())
    }

    /// The cells of row `row` with widgets, and the panel round those of each.
    pub(super) fn panels_in(&self, row: RowId) -> Vec<(CellKey, UIElement)> {
        let all = self.hosts.all.borrow();
        let of = all.iter().filter(|host| host.key.row == row);
        of.map(|host| (host.key, host.around.clone())).collect()
    }

    /// Those in the rows in view, if only in part.
    pub(crate) fn cells_in_view(&self) -> Vec<CellKey> {
        let mut cells = self.cells();
        let state = self.state.borrow();
        cells.retain(|key| plan::is_in_view(&state, *key));
        cells
    }

    /// Put each where its cell is now. Out of view they stay there too, and are cut: one
    /// that has the focus keeps it, and what is being typed.
    pub(super) fn place_cells(&self, dress: &Dress, size: (f64, f64)) -> Result<()> {
        if self.hosts.all.borrow().is_empty() {
            return Ok(());
        }
        let header = f64::from(dress.sizes.header);
        self.hosts.cut.cast::<IRectangleGeometry>()?.SetRect(Rect {
            x: 0.0,
            y: header as f32,
            width: size.0 as f32,
            height: (size.1 - header).max(0.0) as f32,
        })?;
        let (moves, places) = {
            let state = self.state.borrow();
            let mut all = self.hosts.all.borrow_mut();
            let mut moves = Vec::new();
            // Most often they are in order already.
            for to in 1..all.len() {
                let rank = |host: &Host| plan::cell_rank(&state, host.key);
                let of = rank(&all[to]);
                let at = all[..to].partition_point(|host| rank(host) <= of);
                if at < to {
                    let host = all.remove(to);
                    all.insert(at, host);
                    moves.push((to as u32, at as u32));
                }
            }
            let places = all.iter().filter_map(|host| {
                let to = plan::cell_at(&state, dress, host.key)?;
                (host.at.replace(to) != to).then(|| (host.around.clone(), to))
            });
            (moves, places.collect::<Vec<_>>())
        };
        let list = self.hosts.list()?.cast::<IUIElementCollection>()?;
        for (from, to) in moves {
            list.Move(from, to)?;
        }
        for (around, to) in places {
            put(&around, to)?;
        }
        Ok(())
    }

    /// The cell that `element` is in.
    fn cell_with(&self, element: &DependencyObject) -> Option<CellKey> {
        let mut at = Some(element.clone());
        while let Some(now) = at {
            {
                let all = self.hosts.all.borrow();
                let host = all.iter().find(|host| {
                    let canvas = host.canvas.cast::<DependencyObject>();
                    canvas.is_ok_and(|canvas| canvas == now)
                });
                if let Some(host) = host {
                    return Some(host.key);
                }
            }
            at = VisualTreeHelper::GetParent(&now).ok();
        }
        None
    }

    /// The first control of `cells`, or the last one.
    fn stop_in(&self, cells: &[CellKey], last: bool) -> Option<DependencyObject> {
        let found = |key: &CellKey| {
            let canvas = {
                let all = self.hosts.all.borrow();
                let host = all.iter().find(|host| host.key == *key)?;
                host.canvas.cast::<DependencyObject>().ok()?
            };
            match last {
                true => FocusManager::FindLastFocusableElement(&canvas).ok(),
                false => FocusManager::FindFirstFocusableElement(&canvas).ok(),
            }
        };
        match last {
            true => cells.iter().rev().find_map(found),
            false => cells.iter().find_map(found),
        }
    }

    /// The keyboard goes to a control in a cell. By Tab it goes only to some of them.
    pub(super) fn going(&self, args: &GettingFocusEventArgs) -> Result<()> {
        let back = match args.Direction()? {
            FocusNavigationDirection::Next => false,
            FocusNavigationDirection::Previous => true,
            _ => return Ok(()),
        };
        let Some(to) = self.cell_with(&args.NewFocusedElement()?) else {
            return Ok(());
        };
        let from = args.OldFocusedElement().ok();
        let from = from.and_then(|from| self.cell_with(&from));
        let (has_lead, lead) = {
            let state = self.state.borrow();
            let shows = |row: &u32| plan::is_row_in_view(&state, *row);
            let row = state.lead.filter(shows).and_then(|row| state.row(row));
            (state.lead.is_some(), row.map(|row| row.id))
        };
        // Which the user may have clicked in another row than that.
        let row = from.map(|from| from.row).filter(|_| has_lead);
        let mut cells = match row.or(lead) {
            Some(row) => {
                let mut cells = self.cells();
                cells.retain(|cell| cell.row == row);
                cells
            }
            None => self.cells_in_view(),
        };
        if !cells.contains(&to) {
            // On from one of them: out of the table.
            if from.is_some() {
                cells.clear();
            }
            let stop = match (self.stop_in(&cells, back), back) {
                (Some(stop), _) => Some(stop),
                (None, true) => Some(self.panel.cast()?),
                (None, false) => {
                    let after = self.host.get().and_then(|host| (host.after)());
                    after.map(|after| after.cast()).transpose()?
                }
            };
            let Some(stop) = stop else {
                return Ok(());
            };
            args.TrySetNewFocusedElement(&stop)?;
            if self.cell_with(&stop).is_none() {
                return Ok(());
            }
        }
        let shown = self.cell_with(&args.NewFocusedElement()?);
        if let Some(cell) = shown {
            self.cell_has_controls(cell.row)?;
            self.scroll.stop();
            let mut state = self.state.borrow_mut();
            if let Some(index) = state.index_of(cell.row) {
                state.scroll_to_row(self.id, index, RowAlign::Nearest);
            }
            drop(state);
            self.changed();
        }
        Ok(())
    }

    /// The wheel over a control that has no use for it.
    pub(super) fn wheel_over_cell(&self, args: &PointerRoutedEventArgs) -> Result<()> {
        let args = args.cast::<IPointerRoutedEventArgs>()?;
        // Under a menu it does nothing, as over the rows (`content/wheel.rs`).
        if !self.tell.is_pointer_free() {
            return args.SetHandled(true);
        }
        let point = args.GetCurrentPoint(None)?.cast::<IPointerPoint>()?;
        let props = point.Properties()?.cast::<IPointerPointProperties>()?;
        let across = props.IsHorizontalMouseWheel()?;
        // At the end it goes on to what the table is in, as from the rows.
        if self.scroll.turn(props.MouseWheelDelta()?, across)? {
            args.SetHandled(true)?;
        }
        Ok(())
    }
}

fn put(around: &UIElement, (x, y): (f64, f64)) -> Result<()> {
    Canvas::SetLeft(around, x)?;
    Canvas::SetTop(around, y)
}

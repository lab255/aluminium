//! What the user does with the header: a click on a title asks for another order, its
//! trailing edge is dragged to another width or, with two clicks, is as far as the
//! column needs, and a title is dragged to another place where the app lets it. The
//! core answers each with a new model, and nothing of it is another here until then.
//!
//! By the keyboard it is a stop of its own before the rows, where there is an order to
//! ask for: Left and Right go from title to title, and Space or Return click one.

use aluminium_core::protocol::{ColumnId, Event, Key, Modifiers};
use aluminium_windows::table_rules::{
    first_title, header_at, header_takes_keys, title_shown_at, Resize,
};

use super::columns::{self, Head};
use super::windows_only::Table;
use crate::xaml::{cursor, Result};

/// A title goes along with the pointer after this, in points.
const PULL: f64 = 4.0;

/// A press in the header that is not over.
#[derive(Clone, Copy)]
pub(super) enum Grab {
    /// On a title, at `from`. Released there it is a click.
    Title { column: ColumnId, from: f64 },
    /// Of an edge, from `from`. `told` is the width that the core knows.
    Edge { of: Resize, from: f64, told: f32 },
    /// Of a title that is on its way to before column `gap`.
    Moving { column: ColumnId, gap: usize },
}

impl Table {
    /// What is at `at` of the header: a column, and whether that is its edge.
    pub(super) fn head_at(&self, at: (f64, f64)) -> Option<(usize, bool)> {
        let state = self.state.borrow();
        let is_in = self.is_in_head(at) && (0.0..state.viewport().0).contains(&at.0);
        header_at(&state, at.0).filter(|_| is_in)
    }

    pub(super) fn is_in_head(&self, (_, y): (f64, f64)) -> bool {
        (0.0..self.header()).contains(&y)
    }

    /// Column `index`, if the app lets the user do `what` with it.
    fn column(
        &self,
        index: usize,
        what: impl Fn(&aluminium_core::protocol::TableColumnSpec) -> bool,
    ) -> Option<ColumnId> {
        let state = self.state.borrow();
        let column = state.model.as_ref()?.columns.get(index)?;
        what(column).then_some(column.id)
    }

    pub(super) fn head_press(&self, at: (f64, f64), count: u32) {
        let grab = self.head_at(at).and_then(|(index, is_edge)| {
            if !is_edge {
                let column = self.column(index, |_| true)?;
                return Some(Grab::Title { column, from: at.0 });
            }
            let of = Resize::of(&self.state.borrow(), index)?;
            if count == 2 {
                self.fit_column(index, of);
                return None;
            }
            let told = of.by(0.0);
            Some(Grab::Edge {
                of,
                from: at.0,
                told,
            })
        });
        self.grab.set(grab);
        self.changed();
    }

    /// As wide as it needs to be.
    fn fit_column(&self, index: usize, of: Resize) {
        let dress = self.dress.borrow().clone();
        let (Some(dress), Some(host)) = (dress, self.host.get()) else {
            return;
        };
        let state = self.state.borrow();
        let width = columns::fitted(&state, &dress, &host.measure, index);
        drop(state);
        if let Some(width) = width.filter(|width| *width != of.by(0.0)) {
            self.resize(of, width);
        }
    }

    fn resize(&self, of: Resize, width: f32) {
        let (id, column) = (self.id, of.column);
        (self.tell)(Event::ColumnResized { id, column, width });
    }

    /// The pointer that pressed is at `x` now.
    pub(super) fn head_drag(&self, x: f64) {
        let Some(grab) = self.grab.get() else {
            return;
        };
        let gap = || columns::gap_at(&self.state.borrow(), x);
        let now = match grab {
            Grab::Title { column, from } if (x - from).abs() >= PULL && self.can_move() => {
                Grab::Moving { column, gap: gap() }
            }
            Grab::Title { .. } => return,
            Grab::Edge { of, from, told } => {
                let width = of.by((x - from) as f32);
                if width == told {
                    return;
                }
                self.resize(of, width);
                let told = width;
                Grab::Edge { of, from, told }
            }
            Grab::Moving { column, .. } => Grab::Moving { column, gap: gap() },
        };
        self.grab.set(Some(now));
        self.changed();
    }

    fn can_move(&self) -> bool {
        let state = self.state.borrow();
        (state.model.as_ref()).is_some_and(|model| model.reorderable_columns)
    }

    /// The press ended at `at`.
    pub(super) fn head_release(&self, at: (f64, f64)) {
        let Some(grab) = self.grab.take() else {
            return;
        };
        self.changed();
        match grab {
            Grab::Title { column, .. } => {
                let hit = self.head_at(at).filter(|(_, is_edge)| !is_edge);
                let sorts = hit.and_then(|(index, _)| self.column(index, |c| c.sortable));
                if sorts == Some(column) {
                    self.ask_for_order(column);
                }
            }
            Grab::Moving { column, gap } => {
                let from = self.state.borrow().column_at(column);
                if let Some(to) = from.and_then(|from| columns::moved(from, gap)) {
                    let (id, to) = (self.id, to as u32);
                    (self.tell)(Event::ColumnMoved { id, column, to });
                }
            }
            Grab::Edge { .. } => {}
        }
    }

    pub(super) fn ask_for_order(&self, column: ColumnId) {
        (self.tell)(Event::SortRequested {
            id: self.id,
            column,
        });
    }

    /// The pointer is at `at`, or not over the table, and no button is down.
    pub(super) fn head_hover(&self, at: Option<(f64, f64)>) {
        let hit = at.and_then(|at| self.head_at(at));
        if self.head_over.replace(hit) != hit {
            self.changed();
        }
        let is_edge = hit.is_some_and(|(_, is_edge)| is_edge);
        if self.edge_cursor.replace(is_edge) != is_edge {
            use aluminium_core::protocol::CursorKind::{Default, ResizeHorizontal};
            let kind = if is_edge { ResizeHorizontal } else { Default };
            // Without it the edge can be dragged just as well.
            if let Ok(panel) = crate::kinds::Control::element(self) {
                let _ = cursor::set(&panel, kind);
            }
        }
    }

    /// What the header shows of all that.
    pub(super) fn head(&self) -> Head {
        let state = self.state.borrow();
        let (pressed, gap) = match self.grab.get() {
            Some(Grab::Title { column, .. }) => (Some(column), None),
            Some(Grab::Moving { column, gap }) => (Some(column), Some(gap)),
            Some(Grab::Edge { .. }) => return Head::default(),
            None => (None, None),
        };
        let pressed = pressed.and_then(|column| state.column_at(column));
        // Where it is already, it does not go.
        let moves = |gap: &usize| pressed.is_some_and(|from| columns::moved(from, *gap).is_some());
        Head {
            hovered: self.head_over.get().map(|(index, _)| index),
            pressed,
            gap: gap.filter(moves),
        }
    }

    /// The title that has the keyboard.
    pub(super) fn head_focus(&self) -> Option<usize> {
        let column = self.on_head.get()?;
        let state = self.state.borrow();
        let has = header_takes_keys(&state);
        // The app may have taken it away.
        has.then(|| (state.column_at(column)).unwrap_or_else(|| first_title(&state)))
    }

    /// The keyboard goes to title `index`, which shows then, or with `None` to the
    /// rows.
    pub(super) fn focus_head(&self, index: Option<usize>) -> Result<()> {
        let column = index.and_then(|index| self.column(index, |_| true));
        self.on_head.set(column);
        if let Some(index) = index {
            let to = title_shown_at(&self.state.borrow(), index);
            self.scroll.stop();
            self.state.borrow_mut().scroll_sideways_to(to);
        }
        self.changed();
        self.draw_ring()
    }

    /// The keyboard came by Tab: to the header first, or `back` to the rows.
    pub(super) fn enter(&self, back: bool) {
        let first = {
            let state = self.state.borrow();
            (!back && header_takes_keys(&state)).then(|| first_title(&state))
        };
        let _ = self.focus_head(first);
    }

    /// A key, if the keyboard is in the header or goes there with it: whether it is
    /// used. `None`: it is the rows'.
    pub(super) fn head_key(&self, key: Key, modifiers: Modifiers) -> Result<Option<bool>> {
        let back = key == Key::Tab && modifiers == Modifiers::SHIFT;
        let Some(at) = self.head_focus() else {
            let first = {
                let state = self.state.borrow();
                (back && header_takes_keys(&state)).then(|| first_title(&state))
            };
            if first.is_some() {
                self.focus_head(first)?;
            }
            return Ok(first.map(|_| true));
        };
        if back {
            // It leaves the table.
            self.on_head.set(None);
        }
        if !modifiers.is_empty() {
            return Ok(Some(false));
        }
        let count = {
            let state = self.state.borrow();
            state.model.as_ref().map_or(0, |model| model.columns.len())
        };
        match key {
            Key::Tab => self.focus_head(None)?,
            Key::ArrowLeft => self.focus_head(Some(at.saturating_sub(1)))?,
            Key::ArrowRight => self.focus_head(Some((at + 1).min(count.saturating_sub(1))))?,
            Key::Space | Key::Enter => {
                let Some(column) = self.column(at, |column| column.sortable) else {
                    return Ok(Some(false));
                };
                self.ask_for_order(column);
            }
            _ => return Ok(Some(false)),
        }
        Ok(Some(true))
    }
}

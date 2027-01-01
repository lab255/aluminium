//! The test driver's table hooks on GTK: readbacks of what a table holds
//! and draws, and the driver's real input (XTEST) on its rows.

use std::rc::Rc;
use std::time::{Duration, Instant};

use aluminium_core::inspect::{PresentedFrame, TableRowSnapshot, TableSelectionSnapshot};
use aluminium_core::protocol::{Event, Modifiers, WidgetId};
use gtk4::glib;
use gtk4::prelude::*;

use super::super::driver::{deliver, move_pointer_to_point, real_pointer, GtkTestDriver};
use super::super::xtest;
use super::{get, view_widget, Inner, Table, View};

/// How long the driver lets a click or a scroll settle at most.
const SETTLE: Duration = Duration::from_millis(400);

/// X keysyms of the modifiers (`X11/keysymdef.h`).
const MODIFIER_KEYS: [(Modifiers, u32); 4] = [
    (Modifiers::SHIFT, 0xffe1),
    (Modifiers::CONTROL, 0xffe3),
    (Modifiers::ALT, 0xffe9),
    (Modifiers::META, 0xffeb),
];

fn table_of(driver: &GtkTestDriver, id: WidgetId) -> Result<Rc<Table>, String> {
    get(&driver.shared, id).ok_or_else(|| format!("widget {id} is not a table"))
}

fn read<T>(table: &Table, f: impl FnOnce(&Inner) -> T) -> Result<T, String> {
    let inner = table
        .inner
        .try_borrow()
        .map_err(|_| format!("table {} is busy", table.id))?;
    Ok(f(&inner))
}

/// Run the main loop until `done` or `max`, then a little longer while
/// anything is pending (the frame after a change).
fn settle(max: Duration, done: impl Fn() -> bool) -> bool {
    let context = glib::MainContext::default();
    let start = Instant::now();
    while start.elapsed() < max {
        while context.pending() {
            context.iteration(false);
        }
        if done() {
            // The frame that shows it.
            let quiet = Instant::now();
            while quiet.elapsed() < Duration::from_millis(40) {
                if context.pending() {
                    context.iteration(false);
                } else {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            return true;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    false
}

impl GtkTestDriver {
    pub(in super::super) fn table_rows_of(
        &self,
        id: WidgetId,
    ) -> Result<Vec<TableRowSnapshot>, String> {
        read(&*table_of(self, id)?, |t| t.state.snapshot_rows())
    }

    pub(in super::super) fn table_selection_of(
        &self,
        id: WidgetId,
    ) -> Result<TableSelectionSnapshot, String> {
        read(&*table_of(self, id)?, |t| {
            TableSelectionSnapshot::new(t.state.revision, t.state.selection.clone(), t.state.lead)
        })
    }

    /// The rows in view, from what GTK laid out (not the model's
    /// arithmetic).
    pub(in super::super) fn table_rows_in_view_of(&self, id: WidgetId) -> Result<Vec<u32>, String> {
        let table = table_of(self, id)?;
        let (_, viewport) = table.native_viewport();
        Ok(table
            .native_rows()
            .into_iter()
            .filter(|(_, y, h, _)| y + h > 0.5 && *y < viewport - 0.5)
            .map(|(i, ..)| i)
            .collect())
    }

    pub(in super::super) fn table_presented_of(
        &self,
        id: WidgetId,
    ) -> Result<Vec<PresentedFrame>, String> {
        let table = table_of(self, id)?;
        let mut inner = table
            .inner
            .try_borrow_mut()
            .map_err(|_| format!("table {id} is busy"))?;
        Ok(inner.state.take_frames())
    }

    /// How many placeholders table `id` showed in its viewport since it
    /// was made, read back from GTK's cells as each frame was presented.
    pub fn table_misses(&self, id: WidgetId) -> Result<u64, String> {
        read(&*table_of(self, id)?, |t| t.state.misses)
    }

    /// How many placeholders GTK bound for table `id`, in view or in the
    /// rows it binds around the viewport.
    pub fn table_bound_misses(&self, id: WidgetId) -> Result<u64, String> {
        read(&*table_of(self, id)?, |t| t.bound_misses)
    }

    /// The objects below table `id`'s control on the accessibility bus, to
    /// `depth` levels, whose role names `keep` keeps, as a screen reader
    /// reads them.
    pub fn table_atspi(
        &self,
        id: WidgetId,
        depth: usize,
        keep: &dyn Fn(&str) -> bool,
    ) -> Result<Vec<super::super::a11y::atspi::NodeInfo>, String> {
        super::super::a11y::atspi::subtree(&self.shared, id, depth, keep)
    }

    /// Perform `action` on the row or cell of table `id` with AT-SPI role
    /// `role` and name `name`, as a screen reader does; whether AT-SPI says
    /// it was performed.
    pub fn table_atspi_perform(
        &mut self,
        id: WidgetId,
        (role, name): (&str, &str),
        action: &str,
    ) -> Result<bool, String> {
        super::super::a11y::atspi::perform_below(&self.shared, id, 4, (role, name), action)
    }

    /// Row `index`'s action over AT-SPI, as a screen reader performs it.
    /// Refused is what is not among the row's actions, or sent no event.
    pub(in super::super) fn press_table_row_of(
        &mut self,
        id: WidgetId,
        index: u32,
    ) -> Result<(), String> {
        let table = table_of(self, id)?;
        let name = read(&table, |t| t.state.row(index).map(super::accessible_name))?;
        let name = name.ok_or_else(|| format!("table {id} holds no row {index}"))?;
        let list = table.view.borrow().as_ref().and_then(View::list).is_some();
        drop(table);
        let role = if list { "list item" } else { "row" };
        let pressed = |driver: &Self| {
            let of_it = |e: &&Event| matches!(e, Event::RowPressed { id: on, .. } if *on == id);
            let log = driver.shared.event_log.borrow();
            log.iter().flatten().filter(of_it).count()
        };
        let before = pressed(self);
        self.table_atspi_perform(id, (role, &name), super::press::NAME)?;
        if pressed(self) > before {
            Ok(())
        } else {
            Err(format!("table {id} refused the press of row {index}"))
        }
    }

    /// Table `id`'s view (a `GtkListView` or `GtkColumnView`), for tests.
    pub fn table_view(&self, id: WidgetId) -> Result<gtk4::Widget, String> {
        Ok(view_widget(&*table_of(self, id)?))
    }

    /// Table `id`'s scrolled window, for tests.
    pub fn table_scrolled(&self, id: WidgetId) -> Result<gtk4::ScrolledWindow, String> {
        Ok(table_of(self, id)?.scrolled.clone())
    }

    /// The colour a picture showing a symbolic icon draws it in (a table
    /// cell's icon, or a composed `Image`), as RGBA; `None` for another
    /// picture.
    pub fn icon_tint(picture: &gtk4::Widget) -> Option<[f32; 4]> {
        super::super::icons::tint_of(picture.downcast_ref::<gtk4::Picture>()?)
    }

    /// Where each column's header title and each bound cell's title text
    /// start and end, in the table's coordinates: `(column, header title x
    /// range, cell text x ranges)`. For the alignment test.
    pub fn table_text_columns(&self, id: WidgetId) -> Result<Vec<TextColumn>, String> {
        table_of(self, id)?.text_columns()
    }

    /// Scroll table `id` until row `top` is at its top edge (or as far as
    /// it goes): the wheel, through XTEST, for a short way; the scroll
    /// bar's adjustment (what dragging its slider moves) for a long one.
    pub(in super::super) fn scroll_table_to(
        &mut self,
        id: WidgetId,
        top: u32,
    ) -> Result<(), String> {
        let table = table_of(self, id)?;
        for _ in 0..64 {
            let (there, distance) = table.distance_to(top)?;
            if there {
                return Ok(());
            }
            let adj = table.scrolled.vadjustment();
            let before = adj.value();
            let bound = table
                .native_rows()
                .into_iter()
                .find(|(i, ..)| *i == top)
                .map(|(_, y, _, _)| y);
            match bound {
                Some(y) => adj.set_value(before + y),
                None => {
                    // GTK's estimate of the rows it has not bound: the
                    // model's offset, scaled to GTK's range.
                    let (target, content) =
                        read(&table, |t| (t.state.top_of(top), t.state.content_height()))?;
                    let range = adj.upper() - adj.page_size();
                    let model_range = (content - adj.page_size()).max(1.0);
                    let value = if distance.abs() < adj.page_size() * 4.0 {
                        before + distance
                    } else {
                        target / model_range * range
                    };
                    adj.set_value(value.clamp(0.0, range.max(0.0)));
                }
            }
            settle(SETTLE, || {
                table
                    .inner
                    .try_borrow()
                    .is_ok_and(|i| !i.state.has_pending() && i.push_tries == 0)
            });
            if (adj.value() - before).abs() < 0.01 && bound.is_some() {
                break;
            }
        }
        if table.distance_to(top)?.0 {
            return Ok(());
        }
        Err(format!(
            "table {id} did not scroll to row {top}: it shows {:?}",
            self.table_rows_in_view_of(id)?
        ))
    }

    /// Wheel notches (XTEST buttons 4 and 5) over the middle of table
    /// `id`'s rows; positive is down. False when the display takes no
    /// injected input.
    pub fn wheel_table(&mut self, id: WidgetId, notches: i32) -> Result<bool, String> {
        let table = table_of(self, id)?;
        let widget: gtk4::Widget = table.scrolled.clone().upcast();
        let Some(pointer) = real_pointer(&widget) else {
            return Ok(false);
        };
        let (top, height) = table.native_rows_area();
        let middle = (widget.width() as f32 / 2.0, (top + height / 2.0) as f32);
        move_pointer_to_point(&pointer, &widget, middle);
        let button = if notches > 0 { 5 } else { 4 };
        for _ in 0..notches.unsigned_abs() {
            pointer.button(button, true);
            pointer.button(button, false);
        }
        deliver(&widget.display());
        Ok(true)
    }

    /// Click row `index` of table `id` with `modifiers`, held as real keys,
    /// through XTEST at a point a little in from the row's leading edge.
    pub fn click_table_row_with(
        &mut self,
        id: WidgetId,
        index: u32,
        modifiers: Modifiers,
        button: u8,
        count: u32,
    ) -> Result<(), String> {
        let table = table_of(self, id)?;
        let (widget, point) = table.row_point(index)?;
        let pointer = real_pointer(&widget)
            .ok_or_else(|| "the display takes no injected input (XTEST)".to_owned())?;
        let before = pointer.position();
        move_pointer_to_point(&pointer, &widget, point);
        let held = hold_modifiers(&pointer, modifiers)?;
        for _ in 0..count.max(1) {
            pointer.button(button, true);
            pointer.button(button, false);
        }
        for code in held.into_iter().rev() {
            pointer.key(code, false);
        }
        deliver(&widget.display());
        settle(SETTLE, || false);
        if let Some((x, y)) = before {
            pointer.move_to(x, y);
            deliver(&widget.display());
        }
        Ok(())
    }
}

/// Press the keys of `modifiers`; their keycodes, to release.
fn hold_modifiers(pointer: &xtest::Pointer, modifiers: Modifiers) -> Result<Vec<u8>, String> {
    let mut held = Vec::new();
    for (flag, keysym) in MODIFIER_KEYS {
        if modifiers.contains(flag) {
            let code = pointer
                .keycode(keysym)
                .ok_or_else(|| format!("no keycode for {flag:?}"))?;
            pointer.key(code, true);
            held.push(code);
        }
    }
    Ok(held)
}

/// A column's header title and its cells' text, horizontally.
#[derive(Clone, Debug)]
pub struct TextColumn {
    pub column: usize,
    /// The title label's text extent (`None`: no header).
    pub header: Option<(f32, f32)>,
    /// Each bound row's title text extent in this column: `(row, start,
    /// end)`.
    pub cells: Vec<(u32, f32, f32)>,
}

impl Table {
    /// Whether row `top` is at the top edge (or the table is as far as it
    /// goes toward it), and how far the model's offset still is from it:
    /// positive is down.
    fn distance_to(&self, top: u32) -> Result<(bool, f64), String> {
        read(self, |t| {
            let offset = t.state.offset();
            let target = t.state.top_of(top).min(t.state.max_offset());
            let there = (t.state.rows_in_view().first() == Some(&top)
                && (offset - target).abs() < 0.5)
                || (offset - target).abs() < 0.01;
            (there, target - offset)
        })
    }

    /// The scrolled window and the point of row `index`'s middle, 12
    /// points in from its leading edge, in the scrolled window's
    /// coordinates; `Err` when the row is not in view.
    fn row_point(&self, index: u32) -> Result<(gtk4::Widget, (f32, f32)), String> {
        let (header, viewport) = self.native_rows_area();
        let (_, y, h, _) = self
            .native_rows()
            .into_iter()
            .find(|(i, ..)| *i == index)
            .ok_or_else(|| format!("row {index} of table {} is not bound", self.id))?;
        let top = y.max(0.0);
        let bottom = (y + h).min(viewport);
        if bottom <= top {
            return Err(format!("row {index} of table {} is not in view", self.id));
        }
        let widget: gtk4::Widget = self.scrolled.clone().upcast();
        Ok((widget, (12.0, (header + (top + bottom) / 2.0) as f32)))
    }

    fn text_columns(&self) -> Result<Vec<TextColumn>, String> {
        let target: gtk4::Widget = self.root.clone().upcast();
        let columns = read(self, |t| {
            t.state.model.as_ref().map_or(0, |m| m.columns.len())
        })?;
        let mut out: Vec<TextColumn> = (0..columns)
            .map(|column| TextColumn {
                column,
                header: None,
                cells: Vec::new(),
            })
            .collect();
        // Header titles, in the view's order.
        if let Some(cv) = self
            .view
            .borrow()
            .as_ref()
            .and_then(super::View::column_view)
        {
            if let Some(header) = cv.first_child().filter(|h| h.is_visible()) {
                let mut button = header.first_child();
                let mut at = 0;
                while let Some(b) = button {
                    if let (Some(label), Some(col)) = (super::descendant_label(&b), out.get_mut(at))
                    {
                        col.header = label_extent(&label, &target);
                    }
                    at += 1;
                    button = b.next_sibling();
                }
            }
        }
        for item in self.rows.live_items() {
            for cell in item.cells() {
                let Some(cell) = cell.downcast_ref::<super::CellView>() else {
                    continue;
                };
                if !cell.is_mapped() {
                    continue;
                }
                let (index, column) = {
                    let s = cell.shown();
                    (s.index, s.column)
                };
                if let (Some(extent), Some(col)) = (
                    label_extent(cell.title_label(), &target),
                    out.get_mut(column),
                ) {
                    col.cells.push((index, extent.0, extent.1));
                }
            }
        }
        Ok(out)
    }
}

/// Where `label`'s text starts and ends horizontally, in `target`'s
/// coordinates (not the label's allocation: its text is aligned in it).
fn label_extent(label: &gtk4::Label, target: &gtk4::Widget) -> Option<(f32, f32)> {
    if !label.is_mapped() || label.text().is_empty() {
        return None;
    }
    let layout = label.layout();
    let (_, logical) = layout.pixel_extents();
    let (ox, _) = label.layout_offsets();
    let start = gtk4::graphene::Point::new((ox + logical.x()) as f32, 0.0);
    let end = gtk4::graphene::Point::new((ox + logical.x() + logical.width()) as f32, 0.0);
    let a = label.compute_point(target, &start)?;
    let b = label.compute_point(target, &end)?;
    Some((a.x(), b.x()))
}

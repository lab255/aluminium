//! The tables: the row step, which asks the core for the rows in view, and when
//! they show what is new of them.

use std::cell::{Cell, RefCell};

use aluminium_core::backend::SliderDrags;
use aluminium_core::protocol::{ColorValue, Event, NativeParent, WidgetId, WidgetKind, WindowId};
use aluminium_core::rows::TableState;
use aluminium_core::theme::ThemePlace;
use aluminium_windows::line::{Turn, View};
use aluminium_windows::table_rules::{row_step, Measures, Steps};

use super::widgets::{self, Widget};
use super::windows::Inside;
use super::{pointer, WinUiContent};
use crate::bindings::UIElement;
use crate::kinds::table::finger::Touch;
use crate::kinds::table::plan::Dress;
use crate::kinds::table::{Host, Table};
use crate::xaml::Result;

#[derive(Default)]
pub(super) struct Tables {
    ids: RefCell<Vec<WidgetId>>,
    /// The sliders in cells that the user has in hand.
    drags: RefCell<SliderDrags>,
    /// The row step runs: what is asked for meanwhile waits for the next one.
    is_stepping: Cell<bool>,
}

impl Tables {
    pub(super) fn remove(&self, id: WidgetId) {
        self.ids.borrow_mut().retain(|table| *table != id);
    }
}

/// Table `id`, which is a widget now.
pub(super) fn add(content: &WinUiContent, id: WidgetId, table: &Table) {
    content.tables.ids.borrow_mut().push(id);
    let shell = content.shell.clone();
    let (of, me, asks) = (content.me.clone(), content.me.clone(), content.me.clone());
    let ends = content.me.clone();
    table.in_content(Host {
        measure: content.measurer.clone(),
        later: Box::new(move || shell.later()),
        ask_now: Box::new(move || {
            if let Some(content) = asks.upgrade() {
                content.shell.between_turns(|turn| {
                    ask(&content, turn);
                });
            }
        }),
        is_own: Box::new(move |at| {
            let Some((content, table)) =
                of.upgrade().and_then(|c| Some((c.clone(), c.widget(id)?)))
            else {
                return false;
            };
            let frame = widgets::in_window(&content, &table);
            let at = (at.0 + frame.x, at.1 + frame.y);
            pointer::at(&content, table.window, at).is_some_and(|on| on.id == id)
        }),
        after: Box::new(move || after(&*me.upgrade()?, id)),
        end_presses: Box::new(move || {
            if let Some(content) = ends.upgrade() {
                end_presses_in(&content, id);
            }
        }),
    });
}

/// The presses that surfaces and shapes in the cells of table `id` have are over.
fn end_presses_in(content: &WinUiContent, id: WidgetId) {
    let Some(table) = content.widget(id) else {
        return;
    };
    for (_, widget) in content.widgets_in(table.window) {
        let is_held = widget.control.pointer().is_some_and(|p| p.is_held());
        let is_in = || widgets::cell_around(content, &widget).is_some_and(|cell| cell.table == id);
        if is_held && is_in() {
            widget.control.cancel(false);
        }
    }
}

/// What Tab comes to after table `id` and all that is in it: the next widget, or the
/// first one in the window or in its dialog.
fn after(content: &WinUiContent, id: WidgetId) -> Option<UIElement> {
    let mut at = content.widget(id)?;
    loop {
        // A dialog keeps the keyboard.
        if content.modals.borrow().contains(&at.id) {
            break;
        }
        let parent = at.parent;
        let later = {
            let order = content.order.borrow();
            let all = order.get(&parent).map_or(&[][..], |all| &all[..]);
            let here = all.iter().position(|one| *one == at.id)?;
            all[here + 1..].to_vec()
        };
        if let Some(found) = later.into_iter().find_map(|id| first_in(content, id)) {
            return Some(found);
        }
        match parent.container().and_then(|id| content.widget(id)) {
            Some(around) => at = around,
            None => break,
        }
    }
    content.window(at.window)?.first()
}

/// The first place in widget `id` that Tab comes to.
fn first_in(content: &WinUiContent, id: WidgetId) -> Option<UIElement> {
    let widget = content.widget(id)?;
    if widget.hidden.get() {
        return None;
    }
    if widgets::can_focus(content, id) {
        return widget.control.focus_part().ok();
    }
    let inside = [
        NativeParent::SurfaceContent(id),
        NativeParent::ScrollContent(id),
    ];
    inside.into_iter().find_map(|parent| {
        let ids = content.order.borrow().get(&parent).cloned();
        let mut ids = ids.into_iter().flatten();
        ids.find_map(|id| first_in(content, id))
    })
}

/// The button or a finger went down at `at` in `window`, on whatever it is: a slider in
/// a cell holds its row until it is let go, so that the row stays as the table scrolls.
pub(super) fn pressed(content: &WinUiContent, window: WindowId, at: (f32, f32)) {
    if content.tables.ids.borrow().is_empty() {
        return;
    }
    let Some(widget) = pointer::at(content, window, at) else {
        return;
    };
    let is_held = widget.kind == WidgetKind::Slider && widgets::is_usable(content, &widget);
    let cell = widgets::cell_around(content, &widget).filter(|_| is_held);
    let began = cell.and_then(|cell| {
        let mut drags = content.tables.drags.borrow_mut();
        drags.begin(widget.id, cell.table, cell.row)
    });
    if let Some(event) = began {
        content.shell.emit(event);
    }
}

/// A finger came down in `window`: the table under it may scroll with it, also from a
/// control in a cell, but for one that it slides.
pub(super) fn finger_down(content: &WinUiContent, window: WindowId, touch: Touch) {
    if content.tables.ids.borrow().is_empty() {
        return;
    }
    let Some(on) = pointer::at(content, window, touch.at) else {
        return;
    };
    let cell = widgets::cell_around(content, &on).filter(|_| on.control.as_table().is_none());
    let widget = match cell {
        Some(cell) => content.widget(cell.table),
        None => Some(on.clone()),
    };
    let Some(widget) = widget else { return };
    let Some(table) = widget.control.as_table() else {
        return;
    };
    let frame = widgets::in_window(content, &widget);
    let at = (touch.at.0 - frame.x, touch.at.1 - frame.y);
    // The header has its fingers as it has the mouse.
    let is_head = || table.is_in_head((at.0.into(), at.1.into()));
    let stays = on.kind == WidgetKind::Slider || cell.is_none() && is_head();
    table.finger_down(Touch { at, ..touch }, cell.is_some(), stays);
}

pub(super) fn finger_moved(content: &WinUiContent, window: WindowId, touch: Touch) {
    let ids = content.tables.ids.borrow().clone();
    for widget in ids.into_iter().filter_map(|id| content.widget(id)) {
        if let (true, Some(table)) = (widget.window == window, widget.control.as_table()) {
            let frame = widgets::in_window(content, &widget);
            let at = (touch.at.0 - frame.x, touch.at.1 - frame.y);
            content.report(table.finger_moved(Touch { at, ..touch }, None));
        }
    }
}

/// The pointer let go of all that it had, or it is `lost`.
pub(super) fn released(content: &WinUiContent, lost: bool) {
    let ids = content.tables.ids.borrow().clone();
    for id in ids {
        if let Some(widget) = content.widget(id) {
            if let Some(table) = widget.control.as_table() {
                table.finger_up(lost);
            }
        }
        let ended = content.tables.drags.borrow_mut().end_in(id);
        for event in ended {
            content.shell.emit(event);
        }
    }
}

/// Widget `id` goes.
pub(super) fn let_go_of(content: &WinUiContent, id: WidgetId) {
    let ended = content.tables.drags.borrow_mut().end(id);
    if let Some(event) = ended {
        content.shell.emit(event);
    }
}

/// A widget went from `parent`: if that is a cell, and it was the last one there, the
/// table forgets the cell.
pub(super) fn left_cell(content: &WinUiContent, parent: NativeParent) -> Result<()> {
    let NativeParent::TableCell(key) = parent else {
        return Ok(());
    };
    let is_empty = content
        .order
        .borrow()
        .get(&parent)
        .is_none_or(|all| all.is_empty());
    if !is_empty {
        return Ok(());
    }
    content.order.borrow_mut().remove(&parent);
    match content
        .widget(key.table)
        .as_ref()
        .and_then(|w| w.control.as_table())
    {
        Some(table) => table.forget_cell(key),
        None => Ok(()),
    }
}

struct Step<'c>(&'c WinUiContent, &'c Turn);

impl Steps for Step<'_> {
    fn tables(&self) -> Vec<WidgetId> {
        self.0.tables.ids.borrow().clone()
    }

    fn with<R>(&self, id: WidgetId, act: impl FnOnce(&mut TableState) -> R) -> Option<R> {
        self.0.widget(id)?.control.as_table()?.with(act)
    }

    fn tell(&self, event: Event) -> bool {
        self.1.tell(event)
    }

    fn is_ending(&self) -> bool {
        self.0.shell.is_ending()
    }
}

/// Ask for the rows that are in view, or that another program wants. Whether any were
/// asked for; `None`: there is nothing to do.
fn ask(content: &WinUiContent, turn: &Turn) -> Option<bool> {
    let tables = &content.tables;
    if tables.ids.borrow().is_empty() || tables.is_stepping.replace(true) {
        return None;
    }
    let step = Step(content, turn);
    let sent = || -> u64 {
        let ids = step.tables().into_iter();
        ids.filter_map(|id| step.with(id, |table| table.sent)).sum()
    };
    dress(content);
    let before = sent();
    row_step(&step);
    tables.is_stepping.set(false);
    Some(sent() != before)
}

/// Ask for the rows that are in view, and show all tables. With nothing of the
/// core's under way.
pub(super) fn step(content: &WinUiContent, turn: &Turn) -> Result<()> {
    let Some(asked) = ask(content, turn) else {
        return Ok(());
    };
    let step = Step(content, turn);
    // What it was told may have been another theme.
    dress(content);
    focus(content);
    let mut waits = false;
    for id in step.tables() {
        if let Some(table) = content.widget(id) {
            let Some(table) = table.control.as_table() else {
                continue;
            };
            table.show()?;
            waits |= table.with(|table| table.has_pending()) == Some(true);
        }
    }
    // Shorter rows than it thought: as many rounds again in a turn of their own,
    // as long as that brings any.
    if waits && asked {
        content.shell.later();
    }
    Ok(())
}

/// `event`, whose turn it is, as the core gets it; `late`: whether a dialog has come
/// over a widget since it happened. What the user did with a table that they cannot
/// reach any more is not done.
pub(super) fn telling(
    content: &WinUiContent,
    late: impl Fn(WidgetId) -> bool,
    event: Event,
) -> Option<Event> {
    let id = match &event {
        Event::RowSelectionChanged { id, .. }
        | Event::RowsActivated { id, .. }
        | Event::RowSelectIntent { id, .. }
        | Event::RowPressed { id, .. }
        | Event::TableTypeSelect { id, .. }
        | Event::RowMenuRequested { id, .. }
        | Event::SortRequested { id, .. }
        | Event::ColumnResized { id, .. }
        | Event::ColumnMoved { id, .. } => *id,
        _ => return Some(event),
    };
    let widget = content.widget(id)?;
    let may = !late(id) && widgets::is_usable(content, &widget);
    widget.control.as_table()?.told(event, may)
}

/// A finger tapped in `window`, for the `count`th time at this place: a table under it
/// hears of that here, as it may scroll it instead until then.
pub(super) fn tapped(
    content: &WinUiContent,
    window: WindowId,
    at: (f32, f32),
    count: u32,
) -> Result<bool> {
    if pointer::is_held(content, window) {
        return Ok(false);
    }
    let Some(widget) = pointer::at(content, window, at) else {
        return Ok(false);
    };
    let Some(table) = widget.control.as_table() else {
        return Ok(false);
    };
    let frame = widgets::in_window(content, &widget);
    table.tapped((at.0 - frame.x, at.1 - frame.y), count)?;
    Ok(true)
}

/// Each is told whether it has the keyboard.
fn focus(content: &WinUiContent) {
    let ids = content.tables.ids.borrow().clone();
    let tab = content.tab.get().filter(|_| content.by_key.get());
    for widget in ids.into_iter().filter_map(|id| content.widget(id)) {
        if let Some(table) = widget.control.as_table() {
            let now = content.focus_in(widget.window);
            table.has_focus(matches!(now, Inside::Widget(id) if id == widget.id), tab);
        }
    }
}

/// Every table as its theme and its window have it now.
fn dress(content: &WinUiContent) {
    let ids = content.tables.ids.borrow().clone();
    for widget in ids.into_iter().filter_map(|id| content.widget(id)) {
        if let (Some(table), Some(dress)) = (widget.control.as_table(), dress_of(content, &widget))
        {
            table.dress(dress);
        }
    }
}

fn dress_of(content: &WinUiContent, widget: &Widget) -> Option<Dress> {
    let view = content.shell.view(widget.window)?;
    let model = widget.control.as_table()?.model()?;
    // Asked with nothing borrowed: a theme that is worked out is the app's code.
    let core = content.shell.core();
    let theme = core
        .theme_at(ThemePlace::Widget(widget.id))
        .or_else(|| core.theme_at(ThemePlace::Window(widget.window)))
        .or_else(|| core.theme_at(ThemePlace::App))?;
    let scale = f64::from(view.dpi) / 96.0;
    let mut dress = Dress::of(&theme, &model, scale, view.is_high_contrast());
    look_up(&mut dress.sizes, &view);
    Some(dress)
}

/// The colours that the theme names, as the window has them.
fn look_up(sizes: &mut Measures, view: &View) {
    let colors = [
        &mut sizes.indicator_selected,
        &mut sizes.indicator_unfocused,
        &mut sizes.header_hover,
        &mut sizes.header_pressed,
        &mut sizes.header_sorted,
    ];
    for color in colors.into_iter().flatten() {
        *color = ColorValue::Rgba(view.color(*color));
    }
}

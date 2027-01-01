//! The tables: the row step, which asks the core for the rows in view, and when
//! they show what is new of them.

use std::cell::{Cell, RefCell};

use aluminium_core::protocol::{ColorValue, Event, WidgetId, WindowId};
use aluminium_core::rows::TableState;
use aluminium_core::theme::ThemePlace;
use aluminium_windows::line::{Turn, View};
use aluminium_windows::table_rules::{row_step, Measures, Steps};

use super::widgets::{self, Widget};
use super::windows::Inside;
use super::{pointer, WinUiContent};
use crate::kinds::table::plan::Dress;
use crate::kinds::table::{Host, Table};
use crate::xaml::Result;

#[derive(Default)]
pub(super) struct Tables {
    /// The core may have them from here.
    pub(super) are_on: bool,
    ids: RefCell<Vec<WidgetId>>,
    /// The row step runs: what is asked for meanwhile waits for the next one.
    is_stepping: Cell<bool>,
}

impl Tables {
    pub(super) fn new(are_on: bool) -> Self {
        Self {
            are_on,
            ..Self::default()
        }
    }

    pub(super) fn remove(&self, id: WidgetId) {
        self.ids.borrow_mut().retain(|table| *table != id);
    }
}

/// Table `id`, which is a widget now.
pub(super) fn add(content: &WinUiContent, id: WidgetId, table: &Table) {
    content.tables.ids.borrow_mut().push(id);
    let shell = content.shell.clone();
    table.in_content(Host {
        measure: content.measurer.clone(),
        later: Box::new(move || shell.later()),
    });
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

/// Ask for the rows that are in view, and show all tables. With nothing of the
/// core's under way.
pub(super) fn step(content: &WinUiContent, turn: &Turn) -> Result<()> {
    let tables = &content.tables;
    if tables.ids.borrow().is_empty() || tables.is_stepping.replace(true) {
        return Ok(());
    }
    let step = Step(content, turn);
    let sent = || -> u64 {
        let ids = step.tables().into_iter();
        ids.filter_map(|id| step.with(id, |table| table.sent)).sum()
    };
    dress(content);
    let before = sent();
    row_step(&step);
    let asked = sent() != before;
    tables.is_stepping.set(false);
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

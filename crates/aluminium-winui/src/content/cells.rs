//! The cell grids: what each asks of its window and of the core, and when it is told
//! of the keyboard (`kinds/cell_grid.rs`).

use std::rc::{Rc, Weak};
use std::sync::Arc;

use aluminium_core::cells::CellText;
use aluminium_core::protocol::{Event, Rgba, WidgetId, WindowId};
use aluminium_windows::line::{Shell, View};
use windows::Win32::Foundation::RECT;
use windows::Win32::UI::WindowsAndMessaging::{MSG, WM_KEYDOWN, WM_SYSKEYDOWN};

use super::widgets::{self, Widget};
use super::windows::Inside;
use super::{ring, WinUiContent};
use crate::kinds::cell_grid::{Around, CellGrid};
use crate::xaml::Result;

/// Around grid `id`.
struct Place {
    content: Weak<WinUiContent>,
    shell: Shell,
    window: WindowId,
    id: WidgetId,
}

impl Around for Place {
    fn shell(&self) -> &Shell {
        &self.shell
    }

    fn view(&self) -> Option<View> {
        self.shell.view(self.window)
    }

    fn behind(&self, view: &View) -> Rgba {
        let content = self.content.upgrade();
        content.map_or(Rgba::rgb(0, 0, 0), |content| {
            ring::behind(&content, self.id, view)
        })
    }

    fn on_screen(&self) -> Option<RECT> {
        Some(widgets::bounds(&*self.content.upgrade()?, self.id)?.rect)
    }

    fn text(&self) -> Option<Arc<CellText>> {
        self.shell.core().cell_text(self.id)
    }
}

/// Grid `id` was made, and nothing is set in it yet.
pub(super) fn created(content: &WinUiContent, window: WindowId, id: WidgetId, grid: &CellGrid) {
    grid.put_in(Rc::new(Place {
        content: content.me.clone(),
        shell: content.shell.clone(),
        window,
        id,
    }));
    content.grids.borrow_mut().push(id);
}

/// Do `act` with every grid there is, and nothing borrowed.
pub(super) fn each(
    content: &WinUiContent,
    mut act: impl FnMut(&Widget, &CellGrid) -> Result<()>,
) -> Result<()> {
    let ids = content.grids.borrow().clone();
    for widget in ids.into_iter().filter_map(|id| content.widget(id)) {
        if let Some(grid) = widget.control.as_cells() {
            act(&widget, grid)?;
        }
    }
    Ok(())
}

/// The colours of `window` are others, or its scale.
pub(super) fn restyle(content: &WinUiContent, window: WindowId) -> Result<()> {
    each(content, |widget, grid| match widget.window == window {
        true => grid.restyle(),
        false => Ok(()),
    })
}

/// A turn is over: who has the keyboard now, and what the grids have to say.
pub(super) fn idle(content: &WinUiContent) -> Vec<Event> {
    let mut owed = Vec::new();
    let done = each(content, |widget, grid| {
        let now = content.focus_in(widget.window);
        owed.extend(grid.owed());
        grid.has_focus(matches!(now, Inside::Widget(id) if id == widget.id))
    });
    content.report(done);
    owed
}

/// Whether `msg` is a key with which the user types into a grid of `window`, which
/// then has it.
pub(super) fn types(
    content: &WinUiContent,
    window: Option<WindowId>,
    msg: &MSG,
    is_named: bool,
) -> bool {
    if content.grids.borrow().is_empty() || !matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN) {
        return false;
    }
    let inside = window.map(|window| content.focus_in(window));
    let Some(Inside::Widget(id)) = inside else {
        return false;
    };
    let widget = content.widget(id);
    let grid = widget.as_ref().and_then(|widget| widget.control.as_cells());
    grid.is_some_and(|grid| grid.types(msg, is_named))
}

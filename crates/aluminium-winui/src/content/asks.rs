//! The user asks for a context menu: whose it is, and where. The shell shows
//! it (`Shell::menu_asked`).

use aluminium_core::protocol::{Event, NativeParent, WidgetId, WindowId};
use windows_core::Interface;

use super::windows::Inside;
use super::{pointer, widgets, WinUiContent};
use crate::bindings::{
    ContextRequestedEventArgs, IContextRequestedEventArgs, IRightTappedRoutedEventArgs,
    RightTappedRoutedEventArgs,
};
use crate::xaml::Result;

/// A right click in `window`, a long press, Shift+F10 or the menu key that no
/// control has used for a menu of its own. It is for the widget under the
/// pointer or the one with the focus, or what that is in: the nearest with a
/// menu of the app's.
pub(super) fn asked(
    content: &WinUiContent,
    window: WindowId,
    args: &ContextRequestedEventArgs,
) -> Result<()> {
    let args = args.cast::<IContextRequestedEventArgs>()?;
    let Some(at) = content.window(window) else {
        return Ok(());
    };
    // `None`: the keyboard asks.
    let at = at.asked_at(&args)?;
    let on = match at {
        Some(at) => pointer::topmost(content, NativeParent::Window(window), at, &|_| true),
        None => match content.focus_in(window) {
            Inside::Widget(id) | Inside::Open(id) => Some(id),
            Inside::Else | Inside::Nothing => None,
        },
    };
    let Some(id) = on.and_then(|id| with_menu(content, id)) else {
        return Ok(());
    };
    // Behind a dialog too: nothing else shows a menu there.
    args.SetHandled(true)?;
    ask(content, id, at);
    Ok(())
}

/// Shift+F10 in the surface `on`, which the app had first and did not use: XAML
/// has not seen it, and asks for nothing.
pub(super) fn by_key(content: &WinUiContent, on: WidgetId) {
    if let Some(id) = with_menu(content, on) {
        ask(content, id, None);
    }
}

/// The menu of widget `id`, at `at` in its window. `None`: the keyboard asks.
fn ask(content: &WinUiContent, id: WidgetId, at: Option<(f32, f32)>) {
    let Some(widget) = content.widget(id) else {
        return;
    };
    let table = widget.control.as_table();
    if !widgets::is_unblocked(content, &widget) || (table.is_some() && !widget.enabled.get()) {
        return;
    }
    // A finger that is still down has pressed no surface. XAML's controls hear
    // of it when it goes up ([`tapped`]).
    for (_, widget) in content.widgets_in(widget.window) {
        if widget.control.pointer().is_some_and(|p| p.is_held()) {
            widget.control.cancel(false);
        }
    }
    let frame = widgets::in_window(content, &widget);
    let inside = at.map(|(x, y)| (x - frame.x, y - frame.y));
    let event = match table {
        Some(table) => table.menu(inside),
        None => {
            let (x, y) = inside.unwrap_or((frame.width / 2.0, frame.height / 2.0));
            Event::ContextMenuRequested { id, x, y }
        }
    };
    content.shell.menu_asked(event, at.is_none());
}

/// The button or the finger of [`asked`] goes up. A control of XAML's that
/// nobody tells of a menu takes the end of a long press for a click.
pub(super) fn tapped(
    content: &WinUiContent,
    window: WindowId,
    args: &RightTappedRoutedEventArgs,
) -> Result<()> {
    let args = args.cast::<IRightTappedRoutedEventArgs>()?;
    let Some(at) = content.window(window) else {
        return Ok(());
    };
    let at = at.tapped_at(&args)?;
    let on = pointer::topmost(content, NativeParent::Window(window), at, &|_| true);
    if on.and_then(|id| with_menu(content, id)).is_some() {
        args.SetHandled(true)?;
    }
    Ok(())
}

/// Widget `id`, or the nearest one it is in, with a menu of the app's.
fn with_menu(content: &WinUiContent, id: WidgetId) -> Option<WidgetId> {
    let widget = content.widget(id)?;
    if widget.has_menu.get() {
        return Some(id);
    }
    let mut around = widgets::around(content, &widget);
    around.find(|around| around.has_menu.get()).map(|a| a.id)
}

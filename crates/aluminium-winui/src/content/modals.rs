//! What is behind a modal surface (`Prop::Modal`), a dialog that the core draws
//! in the window: it has not the keyboard, and the user changes nothing in it,
//! also not by assistive technology. The same rules as for the controls of
//! Windows (`set_aside.rs` of the shell's crate), by the means of XAML.
//!
//! **The focus.** XAML keeps its focused element, and gives it what an input
//! method or a program types. So the window itself has the keyboard while that
//! element is behind a dialog ([`keep_in_reach`]). For the core the widget has
//! the focus still ([`focused`]), and it has it again when nothing is over it
//! any more and nothing in the dialog had it. Otherwise the core gives it back.
//!
//! **As the dialog comes** ([`came`], at the end of each batch): a press or a
//! drag behind it ends, a list that is open closes, and what is being composed
//! is cancelled.

use aluminium_core::protocol::{ModalToolbar, NativeParent, WidgetId, WindowId};
use aluminium_windows::line::Modal;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, IsWindowEnabled, SetFocus};

use super::hover;
use super::widgets::{self, Widget};
use super::windows::{is_or_has, Inside};
use super::WinUiContent;
use crate::bindings::FocusState;

/// What of a window's has the focus no more, or again, for a dialog in it.
#[derive(Default, Clone, Copy)]
pub(super) struct Aside {
    /// Behind the dialog. `None`: nothing had the focus there, or it is the
    /// core's to give back, since something in the dialog has had it.
    waits: Option<Waits>,
    /// What in the dialog had the focus last. A focus from outside on what is
    /// behind it goes back there.
    within: Option<WidgetId>,
}

#[derive(Clone, Copy)]
struct Waits {
    /// The window that had the keyboard; `None`: the app asked for it since.
    hwnd: Option<HWND>,
    /// `None`: something in the toolbar.
    widget: Option<WidgetId>,
}

/// Where a widget is among all of its window, in document order.
fn place(content: &WinUiContent, widget: &Widget) -> Vec<usize> {
    let order = content.order.borrow();
    let among = |id: WidgetId, parent: NativeParent| {
        let all = order.get(&parent)?;
        all.iter().position(|sibling| *sibling == id)
    };
    let around = widgets::around(content, widget).map(|around| (around.id, around.parent));
    let all = std::iter::once((widget.id, widget.parent)).chain(around);
    let mut place: Vec<_> = all.filter_map(|(id, parent)| among(id, parent)).collect();
    place.reverse();
    place
}

/// The modal surfaces that show in `window`, in document order.
fn shown(content: &WinUiContent, window: WindowId) -> Vec<WidgetId> {
    let all = content.modals.borrow().clone();
    let all = all.into_iter().filter_map(|id| content.widget(id));
    let here = all.filter(|modal| modal.window == window && widgets::is_shown(content, modal));
    let mut here: Vec<_> = here
        .map(|modal| (place(content, &modal), modal.id))
        .collect();
    here.sort();
    here.into_iter().map(|(_, id)| id).collect()
}

pub(super) fn modal(content: &WinUiContent, window: WindowId) -> Modal {
    let shown = shown(content, window);
    let toolbar = shown.iter().filter_map(|id| content.widget(*id));
    Modal {
        topmost: shown.last().copied(),
        toolbar: ModalToolbar::together(toolbar.map(|modal| modal.modal_toolbar.get())),
    }
}

/// Whether the topmost dialog in its window is over `widget`: in reach are that
/// one, what is in it, and what comes after it, a menu opened from it say.
pub(super) fn is_behind(content: &WinUiContent, widget: &Widget) -> bool {
    if content.modals.borrow().is_empty() {
        return false;
    }
    let topmost = shown(content, widget.window).pop();
    let topmost = topmost.and_then(|id| content.widget(id));
    topmost.is_some_and(|topmost| place(content, widget) < place(content, &topmost))
}

fn is_id_behind(content: &WinUiContent, id: WidgetId) -> bool {
    let widget = content.widget(id);
    widget.is_some_and(|widget| is_behind(content, &widget))
}

/// A batch is applied, and what it asks the focus for has not got it yet.
pub(super) fn came(content: &WinUiContent) {
    let windows: Vec<_> = content.windows.borrow().values().cloned().collect();
    let mut all = Vec::new();
    for window in windows {
        let here = shown(content, window.id);
        let scope = here.last().and_then(|id| content.widget(*id));
        window
            .scope
            .replace(scope.map(|modal| modal.element.clone()));
        let was = content.modals_shown.borrow().clone();
        let new: Vec<_> = here.iter().filter(|id| !was.contains(id)).collect();
        for id in &new {
            if let Some(modal) = content.widget(**id) {
                let toolbar = modal.modal_toolbar.get();
                content.shell.modal_came(window.id, toolbar);
            }
        }
        let is_new = !new.is_empty();
        all.extend(here);
        if !is_new {
            continue;
        }
        // Its menus close: the user does not reach them any more.
        content.shell.hidden();
        for (_, widget) in content.widgets_in(window.id) {
            if is_behind(content, &widget) {
                widget.control.cancel(false);
                content.report(widget.control.abandon());
            }
        }
        window.let_go();
    }
    if content.modals_shown.replace(all.clone()) != all {
        hover::modals_changed(content);
    }
    // What was disabled, hidden or removed has lost the focus for good.
    for aside in content.aside.borrow_mut().values_mut() {
        aside.waits = aside.waits.filter(|waits| {
            let widget = waits.widget;
            widget.is_none_or(|id| widgets::can_hold_focus(content, id))
        });
    }
    // Now, as what the dialog asks the focus for may not be loaded yet.
    keep_in_reach(content);
}

/// The window has the keyboard itself when what has it in there is behind a
/// dialog, and gives it back when it no longer is. The other windows have their
/// turn when they have the focus.
pub(super) fn keep_in_reach(content: &WinUiContent) {
    if content.modals.borrow().is_empty() && content.aside.borrow().is_empty() {
        return;
    }
    // SAFETY: a plain query.
    let focus = unsafe { GetFocus() };
    let windows: Vec<_> = content.windows.borrow().values().cloned().collect();
    let Some(window) = windows
        .into_iter()
        .find(|window| is_or_has(window.hwnd, focus))
    else {
        return;
    };
    let id = window.id;
    let is_covered = || !shown(content, id).is_empty();
    let was = content.aside.borrow_mut().remove(&id.0);
    let keep = |aside: Aside| {
        content.aside.borrow_mut().insert(id.0, aside);
    };
    if focus == window.hwnd {
        let Some(was) = was else {
            return;
        };
        let waits = was.waits.filter(|waits| match waits.widget {
            Some(widget) => is_id_behind(content, widget),
            None => is_covered(),
        });
        match was.waits {
            None if is_covered() => keep(was),
            Some(_) if waits.is_some() => keep(was),
            Some(waits) => give_back(content, &window, waits),
            None => {}
        }
        return;
    }
    let in_toolbar = content.shell.strip_window(focus).is_some();
    let on = match content.focus_in(id) {
        _ if in_toolbar => None,
        Inside::Widget(on) | Inside::Open(on) => Some(on),
        // Something of XAML's that has no place among the widgets.
        Inside::Else | Inside::Nothing => {
            if let Some(was) = was {
                keep(was);
            }
            return;
        }
    };
    let covered = match on {
        Some(on) => is_id_behind(content, on),
        None => content.shell.blocked(id) && is_covered(),
    };
    if !covered {
        if on.is_some() && is_covered() {
            keep(Aside {
                waits: None,
                within: on,
            });
        }
        return;
    }
    // What had the focus as the dialog came stays the one that waits.
    let first = Aside {
        waits: Some(Waits {
            hwnd: Some(focus),
            widget: on,
        }),
        within: None,
    };
    let aside = was.unwrap_or(first);
    keep(aside);
    let within = aside
        .within
        .filter(|within| widgets::can_focus(content, *within) && !is_id_behind(content, *within));
    // SAFETY: a live window of this thread.
    unsafe {
        let _ = SetFocus(Some(window.hwnd));
    }
    if let Some(within) = within.and_then(|within| content.widget(within)) {
        let _ = within.focus(&content.shell, FocusState::Programmatic);
    }
}

/// Nothing is over what waited for the focus any more.
fn give_back(content: &WinUiContent, window: &super::windows::Window, waits: Waits) {
    let widget = waits.widget.and_then(|id| {
        let widget = content.widget(id);
        widget.filter(|_| widgets::can_hold_focus(content, id))
    });
    if waits.widget.is_some() && widget.is_none() {
        return;
    }
    if let Some(widget) = widget {
        let _ = widget.focus(&content.shell, FocusState::Programmatic);
    }
    let hwnd = waits.hwnd.filter(|hwnd| window.has(*hwnd));
    // XAML may say that the element has the focus, which it had all the time.
    // SAFETY: plain calls on a window of this thread.
    unsafe {
        if let Some(hwnd) = hwnd.filter(|hwnd| IsWindowEnabled(*hwnd).as_bool()) {
            if GetFocus() == window.hwnd {
                let _ = SetFocus(Some(hwnd));
            }
        }
    }
}

/// The app asks for the focus for `widget`: whether that is behind a dialog,
/// and so has it once nothing is over it. Where something in the dialog has the
/// focus the core keeps the request, and gives it after.
pub(super) fn ask(content: &WinUiContent, widget: &Widget) -> bool {
    if !is_behind(content, widget) {
        return false;
    }
    let mut all = content.aside.borrow_mut();
    let aside = all.entry(widget.window.0).or_default();
    let same = aside.waits.filter(|waits| waits.widget == Some(widget.id));
    aside.waits = same.or(Some(Waits {
        hwnd: None,
        widget: Some(widget.id),
    }));
    true
}

/// The widget of `window` that waits for the focus, which it has for the core.
pub(super) fn focused(content: &WinUiContent, window: WindowId) -> Option<WidgetId> {
    content.aside.borrow().get(&window.0)?.waits?.widget
}

/// Whether something in `window` waits for the focus.
pub(super) fn holds(content: &WinUiContent, window: WindowId) -> bool {
    let all = content.aside.borrow();
    all.get(&window.0)
        .is_some_and(|aside| aside.waits.is_some())
}

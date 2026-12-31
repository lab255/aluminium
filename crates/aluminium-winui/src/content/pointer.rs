//! Whose a press of the pointer is, by the contract's rule
//! (`HeadlessUi::hit_test`): the topmost shown widget at the place that takes
//! one. By the frames the core gave, as XAML lets nothing through that it
//! draws, and leaves disabled controls out of what it finds at a place.

use std::rc::Rc;

use aluminium_core::protocol::{NativeParent, WidgetId, WidgetKind, WindowId};

use super::widgets::{self, Widget};
use super::WinUiContent;
use crate::bindings::PointerRoutedEventArgs;

/// The surface or shape in `window` that an event of the pointer is for, if
/// XAML gave it to nobody. A control that something in front lets it through
/// to does not get it: nothing can press it but XAML.
pub(super) fn target(
    content: &WinUiContent,
    window: WindowId,
    args: &PointerRoutedEventArgs,
) -> Option<Rc<Widget>> {
    let at = content.window(window)?.at(args).ok()?;
    let presses = |widget: &Widget| match widget.control.pointer() {
        Some(pointer) => pointer.receives_press(),
        None => !lets_through(widget.kind),
    };
    let id = topmost(content, NativeParent::Window(window), at, &presses)?;
    content.widget(id)
}

/// Whether a press and the hover go through a `kind` to what is behind it.
fn lets_through(kind: WidgetKind) -> bool {
    matches!(
        kind,
        WidgetKind::Label
            | WidgetKind::Image
            | WidgetKind::Divider
            | WidgetKind::ProgressBar
            | WidgetKind::Scroll
    )
}

/// The surfaces that the pointer at `at` is over: the topmost widget that
/// something comes of, and what it is in.
fn under(content: &WinUiContent, window: WindowId, at: (f32, f32)) -> Vec<Rc<Widget>> {
    let wants = |widget: &Widget| match widget.control.pointer() {
        Some(pointer) => pointer.is_wanted(),
        None => !lets_through(widget.kind),
    };
    let id = topmost(content, NativeParent::Window(window), at, &wants);
    let Some(widget) = id.and_then(|id| content.widget(id)) else {
        return Vec::new();
    };
    let around: Vec<_> = widgets::around(content, &widget).collect();
    [widget].into_iter().chain(around).collect()
}

/// The pointer moved in `window`. XAML tells what it draws in front that it is
/// there, and what that is in: what is behind a label hears of it here.
pub(super) fn passed(content: &WinUiContent, window: WindowId, args: &PointerRoutedEventArgs) {
    let Some(Ok(at)) = content.window(window).map(|window| window.at(args)) else {
        return;
    };
    let under = under(content, window, at);
    let was = content.behind.take();
    for id in &was {
        if !under.iter().any(|widget| widget.id == *id) {
            left(content, *id);
        }
    }
    let mut now = Vec::new();
    for widget in under {
        let Some(pointer) = widget.control.pointer() else {
            continue;
        };
        if was.contains(&widget.id) || (pointer.is_hoverable() && !pointer.is_hovered()) {
            pointer.over();
            now.push(widget.id);
        }
    }
    content.behind.borrow_mut().extend(now);
}

/// The pointer is not in any window of XAML's any more.
pub(super) fn gone(content: &WinUiContent) {
    for id in content.behind.take() {
        left(content, id);
    }
}

fn left(content: &WinUiContent, id: WidgetId) {
    if let Some(widget) = content.widget(id) {
        if let Some(pointer) = widget.control.pointer() {
            pointer.left();
        }
    }
}

/// XAML says that the pointer left widget `id`: whether it only went on to
/// something before it that lets it through.
pub(super) fn is_covered(
    content: &WinUiContent,
    window: WindowId,
    id: WidgetId,
    args: &PointerRoutedEventArgs,
) -> bool {
    let Some(Ok(at)) = content.window(window).map(|window| window.at(args)) else {
        return false;
    };
    let front = topmost(content, NativeParent::Window(window), at, &|_| true);
    let Some(front) = front.and_then(|front| content.widget(front)) else {
        return false;
    };
    let is_own = front.id == id || widgets::around(content, &front).any(|around| around.id == id);
    let stays = !is_own
        && under(content, window, at)
            .iter()
            .any(|widget| widget.id == id);
    if stays && !content.behind.borrow().contains(&id) {
        content.behind.borrow_mut().push(id);
    }
    stays
}

/// The pointer of `args` is let go of by what held it. XAML does not tell what
/// else it was over at the press that it has left since.
pub(super) fn let_go(content: &WinUiContent, window: WindowId, args: &PointerRoutedEventArgs) {
    let Some(Ok(at)) = content.window(window).map(|window| window.at(args)) else {
        return;
    };
    for (_, widget) in content.widgets_in(window) {
        if let Some(pointer) = widget.control.pointer() {
            if pointer.is_hovered() && !is_in(content, &widget, at) {
                pointer.left();
            }
        }
    }
}

/// Whether `(x, y)` in the window is in the frame of `widget`, where no scroll
/// view cuts it.
fn is_in(content: &WinUiContent, widget: &Widget, (x, y): (f32, f32)) -> bool {
    let has = |widget: &Widget| {
        let frame = widgets::in_window(content, widget);
        let at = (x - frame.x, y - frame.y);
        at.0 >= 0.0 && at.1 >= 0.0 && at.0 < frame.width && at.1 < frame.height
    };
    let mut views = widgets::around(content, widget).filter(|w| w.kind == WidgetKind::Scroll);
    has(widget) && views.all(|view| has(&view))
}

/// The topmost widget at `(x, y)` in `parent` that `takes` what is asked.
fn topmost(
    content: &WinUiContent,
    parent: NativeParent,
    (x, y): (f32, f32),
    takes: &dyn Fn(&Widget) -> bool,
) -> Option<WidgetId> {
    let ids = content.order.borrow().get(&parent).cloned()?;
    ids.into_iter().rev().find_map(|id| {
        let widget = content.widget(id)?;
        let frame = widget.frame.get();
        let at = (x - frame.x, y - frame.y);
        let inside = at.0 >= 0.0 && at.1 >= 0.0 && at.0 < frame.width && at.1 < frame.height;
        let pointer = widget.control.pointer();
        if widget.hidden.get() || !inside || pointer.is_some_and(|p| !p.is_on(at)) {
            return None;
        }
        let (within, at) = match widget.kind {
            WidgetKind::Scroll => {
                let at = (at.0, at.1 + widget.scrolled());
                (NativeParent::ScrollContent(id), at)
            }
            _ => (NativeParent::SurfaceContent(id), at),
        };
        topmost(content, within, at, takes).or_else(|| takes(&widget).then_some(id))
    })
}

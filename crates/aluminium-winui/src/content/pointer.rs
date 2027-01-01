//! Whose a press of the pointer is, by the contract's rule
//! (`HeadlessUi::hit_test`): the topmost shown widget at the place that takes
//! one. By the frames the core gave, as XAML lets nothing through that it
//! draws, and leaves disabled controls out of what it finds at a place.

use std::rc::Rc;

use aluminium_core::protocol::{Event, NativeParent, WidgetId, WidgetKind, WindowId};
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};

use super::widgets::{self, Widget};
use super::WinUiContent;
use crate::bindings::PointerRoutedEventArgs;
use crate::kinds::pointer::Release;
use crate::xaml::Result;

/// The surface or shape in `window` that an event of the pointer is for, if
/// XAML gave it to nobody. A control that something in front lets it through
/// to does not get it: nothing can press it but XAML. Nothing does while a press
/// is held, whichever finger or button this is: that one has its events itself.
pub(super) fn target(
    content: &WinUiContent,
    window: WindowId,
    args: &PointerRoutedEventArgs,
) -> Option<Rc<Widget>> {
    if is_held(content, window) {
        return None;
    }
    at(content, window, content.window(window)?.at(args).ok()?)
}

/// The widget that a press at `at` in `window` is for.
pub(super) fn at(content: &WinUiContent, window: WindowId, at: (f32, f32)) -> Option<Rc<Widget>> {
    let takes = |widget: &Widget| match widget.control.pointer() {
        Some(pointer) => pointer.takes_press(),
        None => !lets_through(widget.kind),
    };
    let id = topmost(content, NativeParent::Window(window), at, &takes)?;
    content.widget(id)
}

/// A press in `window` that no control of XAML's took. The topmost surface that
/// has any use for it gets the focus; if that is all it wants, the press goes on
/// to what is beneath it, and the focus stays.
pub(super) fn pressed(
    content: &WinUiContent,
    window: WindowId,
    args: &PointerRoutedEventArgs,
) -> Result<()> {
    if is_held(content, window) {
        return Ok(());
    }
    let Some(at) = content.window(window).map(|window| window.at(args)) else {
        return Ok(());
    };
    let receives = |widget: &Widget| match widget.control.pointer() {
        Some(pointer) => pointer.receives_press(),
        None => !lets_through(widget.kind),
    };
    let front = topmost(content, NativeParent::Window(window), at?, &receives);
    let front = front.and_then(|id| content.widget(id));
    if let Some(pointer) = front.as_ref().and_then(|front| front.control.pointer()) {
        pointer.focus(args)?;
    }
    let taker = target(content, window, args);
    match taker.as_ref().and_then(|taker| taker.control.pointer()) {
        Some(pointer) => pointer.pressed(args),
        None => Ok(()),
    }
}

/// Whether the user holds a press on a surface or a shape in `window`.
pub(super) fn is_held(content: &WinUiContent, window: WindowId) -> bool {
    // It asks nothing of XAML.
    let widgets = content.widgets.borrow();
    let mut all = widgets.values().filter(|widget| widget.window == window);
    all.any(|widget| widget.control.pointer().is_some_and(|p| p.is_held()))
}

/// `event` of a surface or a shape as the core gets it, now that its turn has
/// come; `late`: whether a dialog has come over a widget since it happened.
pub(super) fn telling(
    content: &WinUiContent,
    late: impl Fn(WidgetId) -> bool,
    event: Event,
) -> Option<Event> {
    let Event::Pointer(mut event) = event else {
        return Some(event);
    };
    if let Some(release) = Release::from_event(&event) {
        let id = release.id;
        let clicks = !late(id) && is_click(content, release);
        return clicks.then_some(Event::Clicked { id });
    }
    let mut presses = content.presses.borrow_mut();
    let told = presses.told(event.id, event.phase, late(event.id))?;
    if told != event.phase {
        // The end that a press has without a release.
        event.phase = told;
        event.click_count = 0;
    }
    Some(Event::Pointer(event))
}

/// Whether a release is a click by what is there now: the app may have moved,
/// hidden or removed the widget when it heard of the release itself.
fn is_click(content: &WinUiContent, Release { id, at }: Release) -> bool {
    let Some(widget) = content.widget(id) else {
        return false;
    };
    let clicks = widget.control.pointer();
    clicks.is_some_and(|pointer| pointer.is_clickable() && pointer.is_enabled())
        && widgets::is_shown(content, &widget)
        && from_screen(content, widget.window, at).is_some_and(|at| is_in(content, &widget, at))
}

/// Where the pointer of `args` is on the screen, in pixels.
pub(super) fn on_screen(
    content: &WinUiContent,
    window: WindowId,
    args: &PointerRoutedEventArgs,
) -> Option<(i32, i32)> {
    let window = content.window(window)?;
    let (place, (x, y)) = (window.placed.get()?, window.at(args).ok()?);
    let pixels = |units: f32| (units * place.dpi as f32 / 96.0).round() as i32;
    let mut at = POINT {
        x: place.rect.left + pixels(x),
        y: place.rect.top + pixels(y),
    };
    // SAFETY: a live window of this thread; `at` is ours.
    let done = unsafe { ClientToScreen(window.hwnd, &mut at) };
    done.as_bool().then_some((at.x, at.y))
}

/// The same place in the units of the core, as `window` is now.
fn from_screen(content: &WinUiContent, window: WindowId, (x, y): (i32, i32)) -> Option<(f32, f32)> {
    let window = content.window(window)?;
    let place = window.placed.get()?;
    let mut at = POINT { x, y };
    // SAFETY: as above.
    let done = unsafe { ScreenToClient(window.hwnd, &mut at) };
    let units = |pixels: i32| pixels as f32 * 96.0 / place.dpi as f32;
    let at = (units(at.x - place.rect.left), units(at.y - place.rect.top));
    done.as_bool().then_some(at)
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

/// Whether `(x, y)` in the window is on `widget`, where nothing it is in cuts it.
fn is_in(content: &WinUiContent, widget: &Widget, (x, y): (f32, f32)) -> bool {
    let within = |widget: &Widget| {
        let frame = widgets::in_window(content, widget);
        let at = (x - frame.x, y - frame.y);
        let inside = at.0 >= 0.0 && at.1 >= 0.0 && at.0 < frame.width && at.1 < frame.height;
        inside.then_some((at, (frame.width, frame.height)))
    };
    let on = |(at, size)| {
        let pointer = widget.control.pointer();
        pointer.is_none_or(|pointer| pointer.is_on(at, size))
    };
    within(widget).is_some_and(on)
        && widgets::around(content, widget).all(|around| {
            let shows = |(at, size)| around.control.shows_inside(at, size);
            within(&around).is_some_and(shows)
        })
}

/// The topmost widget at `(x, y)` in `parent` that `takes` what is asked.
pub(super) fn topmost(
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
        let size = (frame.width, frame.height);
        let inside = at.0 >= 0.0 && at.1 >= 0.0 && at.0 < size.0 && at.1 < size.1;
        let pointer = widget.control.pointer();
        if widget.hidden.get() || !inside || pointer.is_some_and(|p| !p.is_on(at, size)) {
            return None;
        }
        let (within, at) = match widget.kind {
            WidgetKind::Scroll => {
                let at = (at.0, at.1 + widget.scrolled());
                (NativeParent::ScrollContent(id), at)
            }
            _ => (NativeParent::SurfaceContent(id), at),
        };
        // What the border covers is not there for the pointer either.
        let inside = widget.control.shows_inside(at, size);
        let inside = inside
            .then(|| topmost(content, within, at, takes))
            .flatten();
        inside.or_else(|| takes(&widget).then_some(id))
    })
}

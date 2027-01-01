//! What the pointer hovers, by the contract's rule ("A hoverable surface is
//! hovered while ..."): what it is over by the core's frames, against what was
//! told ([`set`]). Whenever XAML says something of the pointer, and every
//! [`AGAIN`] while a surface is hovered: of another program's window that comes
//! over a pointer that rests, of our window moved from under it, and of a menu
//! or a list that opens there, XAML tells only with the next move.

use std::cell::Cell;
use std::rc::Rc;

use aluminium_core::protocol::{NativeParent, WidgetId, WindowId};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, WindowFromPoint};
use windows_core::EventRevoker;

use super::modals;
use super::pointer::{from_screen, lets_through, topmost};
use super::widgets::{self, Widget};
use super::windows::Window;
use super::WinUiContent;
use crate::bindings::{DispatcherTimer, PointerRoutedEventArgs};
use crate::handler;
use crate::xaml::Result;

/// 50 ms, as with the controls of Windows.
const AGAIN: windows_time::TimeSpan = windows_time::TimeSpan { duration: 500_000 };

/// The clock of [`look`]. It runs while the mouse hovers something.
pub(super) struct Clock {
    _tick: EventRevoker,
    timer: DispatcherTimer,
    runs: Cell<bool>,
}

impl Clock {
    fn new(content: &WinUiContent) -> Result<Self> {
        let timer = DispatcherTimer::new()?;
        timer.SetInterval(AGAIN)?;
        let me = content.me.clone();
        let tick = timer.Tick(handler!(move || {
            if let Some(content) = me.upgrade() {
                look(&content);
            }
        }))?;
        Ok(Clock {
            _tick: tick,
            timer,
            runs: Cell::new(false),
        })
    }
}

impl Drop for Clock {
    fn drop(&mut self) {
        let _ = self.timer.Stop();
    }
}

/// The surfaces that the pointer at `at` is over: the topmost widget that
/// something comes of, and what it is in. What is behind a dialog is not among
/// them, wherever the dialog is.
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
    let all = [widget].into_iter().chain(around);
    all.filter(|widget| !modals::is_behind(content, widget))
        .collect()
}

/// The pointer is over `under`, the innermost first, and over nothing else.
/// Ends are told from the inside out, and what starts from the outside in.
fn set(content: &WinUiContent, under: &[Rc<Widget>]) {
    let was = content.hovered.take();
    for id in was.into_iter().rev() {
        if !under.iter().any(|under| under.id == id) {
            left(content, id);
        }
    }
    let mut now = Vec::new();
    for widget in under.iter().rev() {
        if let Some(pointer) = widget.control.pointer() {
            pointer.over();
            if pointer.is_hovered() {
                now.push(widget.id);
            }
        }
    }
    content.hovered.replace(now);
}

fn left(content: &WinUiContent, id: WidgetId) {
    let widget = content.widget(id);
    if let Some(pointer) = widget.as_ref().and_then(|widget| widget.control.pointer()) {
        pointer.left();
    }
}

/// XAML says where the pointer of `args` is in `window`. It tells what it draws
/// in front, and what that is in: what is behind a label hears of it here.
pub(super) fn passed(content: &WinUiContent, window: WindowId, args: &PointerRoutedEventArgs) {
    let Some(place) = content.window(window) else {
        return;
    };
    let Ok(at) = place.at(args) else {
        return;
    };
    // A finger is not where the cursor is, and XAML tells when it goes.
    let by_mouse = place.is_mouse(args).unwrap_or(false);
    // XAML repeats its last event as what it shows changes, whatever is over
    // the window by then.
    content.by_mouse.set(by_mouse);
    let is_there = place.is_usable() && (!by_mouse || cursor(content, &place).is_some());
    let under = is_there.then(|| under(content, window, at));
    set(content, &under.unwrap_or_default());
    let hovers = !content.hovered.borrow().is_empty();
    clock(content, by_mouse && hovers);
}

/// Where the cursor is in `window`, if it is on the content there and not on
/// another window over it.
fn cursor(content: &WinUiContent, window: &Window) -> Option<(f32, f32)> {
    let mut at = POINT::default();
    // SAFETY: plain queries; `at` is ours.
    let hwnd = unsafe {
        GetCursorPos(&mut at).ok()?;
        WindowFromPoint(at)
    };
    let is_on = window.has(hwnd) && content.shell.strip_window(hwnd).is_none();
    is_on
        .then(|| from_screen(content, window.id, (at.x, at.y)))
        .flatten()
}

/// The clock runs or stops: it is the same one until the content ends, as it
/// may be its tick that stops it.
fn clock(content: &WinUiContent, runs: bool) {
    let made = content.clock.borrow().clone();
    let clock = match made {
        Some(clock) => clock,
        None if !runs => return,
        // Without it XAML tells of the end, if late.
        None => match Clock::new(content) {
            Ok(clock) => content.clock.borrow_mut().insert(Rc::new(clock)).clone(),
            Err(_) => return,
        },
    };
    if clock.runs.replace(runs) != runs {
        let _ = match runs {
            true => clock.timer.Start(),
            false => clock.timer.Stop(),
        };
    }
}

/// What is hovered by where the cursor is now.
fn look(content: &WinUiContent) {
    let windows: Vec<_> = content.windows.borrow().values().cloned().collect();
    let mut usable = windows.into_iter().filter(|window| window.is_usable());
    let under = usable.find_map(|window| {
        let at = cursor(content, &window)?;
        Some(under(content, window.id, at))
    });
    set(content, &under.unwrap_or_default());
    // With nothing hovered the next move tells what comes.
    let hovers = !content.hovered.borrow().is_empty();
    clock(content, hovers);
}

/// A dialog that the core draws came or went, maybe beside the pointer: XAML
/// knows nothing of it. Not for a finger, which is not where the cursor is.
pub(super) fn modals_changed(content: &WinUiContent) {
    if content.by_mouse.get() {
        look(content);
    }
}

/// The pointer is not in `window` any more.
pub(super) fn gone(content: &WinUiContent, window: WindowId) {
    let hovered = content.hovered.borrow().clone();
    for id in hovered.into_iter().rev() {
        if content
            .widget(id)
            .is_some_and(|widget| widget.window == window)
        {
            left(content, id);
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
    let mut under = under(content, window, at).into_iter();
    !is_own && under.any(|widget| widget.id == id)
}

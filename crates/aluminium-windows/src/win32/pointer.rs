//! Pointer interaction on `Surface`s: `Clicked` for `Clickable(true)` and
//! `HoverChanged` for `Hoverable(true)`, plus focus for `Focusable(true)`.
//!
//! * **Click.** The left button going down on the surface itself (not on a
//!   control inside it) captures the mouse; releasing it inside the surface
//!   reports `Clicked`, as a push button does. Releasing outside, or losing
//!   the capture, cancels. A focusable surface also takes focus on the
//!   press.
//! * **Hover.** The pointer entering the surface reports `hovered: true`,
//!   and leaving its bounds `hovered: false`. It may come straight onto a
//!   control inside, whose window gets the move: so each move of the loop
//!   counts for all surfaces around its window ([`moved_over`]), but for
//!   those over a web page, which go to the browser's process. Moving onto a
//!   control inside is still inside: Windows sends the surface
//!   `WM_MOUSELEAVE` then, so it polls the cursor position on a short timer
//!   until the pointer really leaves its rectangle, or another widget of the
//!   window covers the spot under it (a sibling raised over the surface,
//!   an overlay): that widget has the pointer then, as the core's hit test
//!   gives it. A surface that becomes hidden
//!   or loses `Hoverable` while hovered reports `false`, so a hover never
//!   outlives what the app can see (the contract does not specify this
//!   case). While a modal surface is up nothing behind it is hovered: the
//!   batch that shows it ends the hovers there, and after the one that takes
//!   it away the window under the pointer gets a move ([`modals_changed`]).
//! * **Pointer events** (`Prop::PointerEvents`, surfaces and shapes). With
//!   `PRESS`, any button going down reports `Down`, takes the capture
//!   (`SetCapture`) and counts clicks (`logic::ClickCounter`, by the
//!   double-click time and rectangle); its release reports `Up` with the
//!   same count, wherever the pointer is. Other buttons pressed meanwhile
//!   are not reported. With `DRAG`, moves during the capture report
//!   `Move`; with `HOVER`, moves with no button down. Losing the capture
//!   (`WM_CAPTURECHANGED`, which `WM_CANCELMODE` and deactivation cause) or
//!   the widget becoming hidden reports `Cancel` at the last position; a
//!   destroyed widget ends it silently. Positions are logical points from
//!   the widget's origin.
//! * **Hit testing.** A surface that takes no pointer input (no mask, not
//!   clickable, hoverable or focusable, no context menu) lets presses go
//!   to what is beneath it, as `HeadlessUi::hit_test` does: it answers
//!   `WM_NCHITTEST` with `HTTRANSPARENT`, or, when it shows a cursor or a
//!   tooltip (which need it under the pointer), hands its button and move
//!   messages to its parent. One that is only focusable takes the focus
//!   and lets the press go on to what lies beneath it.
//! * **Cursors** (`Prop::Cursor`). The top-level window answers
//!   `WM_SETCURSOR` (which `DefWindowProc` passes up from the window under
//!   the pointer) with the cursor of the nearest widget, from that window
//!   up, that set one; `Default` there leaves the window's own. During a
//!   capture, which gets no `WM_SETCURSOR`, the capturing widget's cursor is
//!   set on each move.

use std::rc::Rc;

use aluminium_core::protocol::{
    CursorKind, Event, Modifiers, NativeParent, PointerButton, PointerEvent, PointerMask,
    PointerPhase, WidgetId, WidgetKind,
};

use super::modals::Began;
use super::order::document_children;
use super::state::{ContentState, WidgetData};
use super::util::{key, signed_x, signed_y};
use super::widget_focus::can_take_focus;
use super::Win32Content;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::MapWindowPoints;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetDoubleClickTime, GetKeyState, IsWindowEnabled, ReleaseCapture, SetCapture,
    SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VIRTUAL_KEY, VK_LBUTTON, VK_LWIN,
    VK_MBUTTON, VK_MENU, VK_RBUTTON, VK_RWIN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetCursorPos, GetMessageTime, GetParent, GetSystemMetrics, GetWindow,
    GetWindowRect, GetWindowThreadProcessId, IsChild, IsWindowVisible, KillTimer, LoadCursorW,
    PostMessageW, SetCursor, SetTimer, WindowFromPoint, GA_PARENT, GA_ROOT, GW_OWNER,
    HTTRANSPARENT, IDC_ARROW, IDC_CROSS, IDC_HAND, IDC_IBEAM, IDC_NO, IDC_SIZEALL, IDC_SIZENS,
    IDC_SIZEWE, SM_CXDOUBLECLK, SM_CYDOUBLECLK, WM_CAPTURECHANGED, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEMOVE, WM_NCHITTEST, WM_RBUTTONDOWN, WM_RBUTTONUP,
    WM_TIMER,
};

/// Timer id (per surface window) of the hover-leave poll.
const HOVER_POLL_TIMER: usize = 0xA1A1;
/// Hover-leave poll interval, milliseconds.
const HOVER_POLL_MS: u32 = 50;

/// Handle a pointer message on Surface `hwnd`; `None` lets the surface's
/// other handling (and then the default procedure) have it.
pub(super) fn surface_message(
    shared: &Rc<Win32Content>,
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    // The others may come while the state is borrowed (`procs.rs`,
    // `refuse_untold`): the focus brings several.
    let ours = matches!(
        msg,
        WM_NCHITTEST
            | WM_LBUTTONDOWN
            | WM_RBUTTONDOWN
            | WM_MBUTTONDOWN
            | WM_LBUTTONUP
            | WM_RBUTTONUP
            | WM_MBUTTONUP
            | WM_CAPTURECHANGED
            | WM_MOUSEMOVE
            | WM_MOUSELEAVE
            | WM_TIMER
    );
    if !ours {
        return None;
    }
    let id = shared.state.borrow().widget_ids.get(&key(hwnd)).copied()?;
    let passive = {
        let st = shared.state.borrow();
        let w = st.widgets.get(&id.0)?;
        let passive = w.pointer_mask == PointerMask::NONE
            && !w.clickable
            && !w.hoverable
            && !w.focusable
            && !w.context_menu;
        (
            passive,
            passive && w.cursor.is_none() && w.tooltip.is_empty(),
        )
    };
    match msg {
        WM_NCHITTEST => passive.1.then_some(LRESULT(HTTRANSPARENT as isize)),
        // A surface that takes no input but shows a tooltip or a cursor
        // stays under the pointer, for those, and is otherwise transparent:
        // a press goes to what is beneath it, the rest to its parent.
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN if passive.0 => {
            Some(press_beneath(shared, hwnd, id, msg, wparam, lparam))
        }
        WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP | WM_MOUSEMOVE if passive.0 => {
            Some(to_parent(hwnd, msg, wparam, lparam))
        }
        // Windows hands a disabled child's mouse input to its parent: a
        // press on a disabled control inside the surface is that
        // control's, which takes none, never the surface's.
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN if on_disabled_child(hwnd, lparam) => {
            Some(LRESULT(0))
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            let button = button_of(msg);
            press(shared, hwnd, id, button, wparam, lparam)
        }
        WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
            let button = button_of(msg);
            let handled = release(shared, hwnd, id, button, wparam, lparam);
            // The default procedure turns a right-button release into
            // WM_CONTEXTMENU, which the context-menu support needs.
            (handled && button != PointerButton::Secondary).then_some(LRESULT(0))
        }
        WM_CAPTURECHANGED => {
            take_pressed(shared, id);
            cancel_capture(shared, id);
            None
        }
        WM_MOUSEMOVE => {
            // One that this loop did not see (`moved_over`): one of the
            // system's delivered it.
            if can_start(shared, id) {
                begin_hover(shared, id, true);
            }
            pointer_move(shared, hwnd, id, wparam, lparam);
            None
        }
        WM_MOUSELEAVE => {
            if is_hovered(shared, id) {
                if cursor_within(hwnd) {
                    // Onto a control inside the surface: poll until the
                    // pointer leaves the surface's rectangle.
                    start_poll(hwnd);
                } else {
                    end_hover(shared, id, hwnd);
                }
            }
            Some(LRESULT(0))
        }
        WM_TIMER if wparam.0 == HOVER_POLL_TIMER => {
            if !is_hovered(shared, id) {
                stop_poll(hwnd);
            } else if !cursor_within(hwnd) {
                end_hover(shared, id, hwnd);
            } else if cursor_on_self(hwnd) {
                // Back on the surface itself: WM_MOUSELEAVE tracks it again.
                stop_poll(hwnd);
                track_leave(hwnd);
            }
            Some(LRESULT(0))
        }
        _ => None,
    }
}

/// The pointer moves over `hwnd`, a message of the loop says: it is over each
/// surface around that window too, whichever of them had it before. The
/// outermost hears of it first.
///
/// Nothing starts in the middle of a change of either half of the state, nor
/// where the pointer is not any more: the next move does it.
pub(super) fn moved_over(shared: &Rc<Win32Content>, hwnd: HWND) {
    let around: Vec<(WidgetId, HWND)> = {
        let Ok(st) = shared.try_state() else {
            return;
        };
        let up = |hwnd: &HWND| {
            // SAFETY: a plain query; of a top-level window it is the desktop.
            let parent = unsafe { GetAncestor(*hwnd, GA_PARENT) };
            (!parent.0.is_null()).then_some(parent)
        };
        std::iter::successors(Some(hwnd), up)
            .filter_map(|hwnd| {
                let id = *st.widget_ids.get(&key(hwnd))?;
                let w = st.widgets.get(&id.0)?;
                let starts = w.hoverable && !w.hovered && !w.hidden;
                (starts && w.kind == WidgetKind::Surface).then_some((id, hwnd))
            })
            .collect()
    };
    for (id, surface) in around.into_iter().rev() {
        // The app's answer to the one before may have changed this one.
        if can_start(shared, id) && cursor_within(surface) {
            begin_hover(shared, id, surface == hwnd);
        }
    }
}

/// Whether surface `id` can be hovered now: shown, asked for, and with no
/// modal surface over it.
fn can_start(shared: &Win32Content, id: WidgetId) -> bool {
    shared.try_state().is_ok_and(|st| {
        let w = st.widgets.get(&id.0);
        w.is_some_and(|w| w.hoverable && !w.hovered && !w.hidden)
            && !super::widget_keys::behind_modal(&st, id)
    })
}

/// The pointer is over surface `id` now; `itself`: not over what is inside it.
fn begin_hover(shared: &Rc<Win32Content>, id: WidgetId, itself: bool) {
    let hwnd = {
        let Ok(mut st) = shared.try_state_mut() else {
            return;
        };
        let Some(w) = st.widgets.get_mut(&id.0) else {
            return;
        };
        w.hovered = true;
        w.hwnd
    };
    if itself {
        track_leave(hwnd);
    } else {
        start_poll(hwnd);
    }
    shared
        .shell
        .deliver_now(Event::HoverChanged { id, hovered: true });
}

/// End a hover that no longer applies after a prop change: the surface was
/// hidden, or `Hoverable` turned off, while the pointer was over it.
pub(super) fn hover_prop_changed(shared: &Rc<Win32Content>, id: WidgetId) {
    let hwnd = {
        let st = shared.state.borrow();
        let Some(w) = st.widgets.get(&id.0) else {
            return;
        };
        if !w.hovered || (w.hoverable && !w.hidden) {
            return;
        }
        w.hwnd
    };
    end_hover(shared, id, hwnd);
}

/// A batch is through: end the hovers behind the modal surfaces shown, the
/// innermost first. Where one `went`, the window under the pointer gets a move
/// a little later, as when Windows takes another window away there, which
/// starts what hovers are there again ([`moved_over`]). Not at once: an app may
/// show a modal surface as a hover starts and end it with that, and the two
/// would leave no time to draw.
pub(super) fn modals_changed(shared: &Rc<Win32Content>, went: bool) {
    let mut behind: Vec<(usize, WidgetId, HWND)> = {
        let st = shared.state.borrow();
        let hovered = st.widgets.iter().filter(|(_, w)| w.hovered);
        let hovered = hovered.map(|(id, w)| (WidgetId(*id), w.hwnd));
        hovered
            .filter(|(id, _)| super::widget_keys::behind_modal(&st, *id))
            .map(|(id, hwnd)| (depth(hwnd), id, hwnd))
            .collect()
    };
    behind.sort_by_key(|(depth, id, _)| std::cmp::Reverse((*depth, id.0)));
    for (_, id, hwnd) in behind {
        end_hover(shared, id, hwnd);
    }
    if went {
        // SAFETY: a timer of this thread, which its procedure ends.
        unsafe { SetTimer(None, 0, HOVER_POLL_MS, Some(move_again)) };
    }
}

/// How many windows are around `hwnd`.
fn depth(hwnd: HWND) -> usize {
    let up = |hwnd: &HWND| {
        // SAFETY: a plain query; of a top-level window it is the desktop.
        let parent = unsafe { GetAncestor(*hwnd, GA_PARENT) };
        (!parent.0.is_null()).then_some(parent)
    };
    std::iter::successors(Some(hwnd), up).count()
}

/// The window of this thread under the pointer gets a move to where that is,
/// unless a button is down: that is a drag's.
unsafe extern "system" fn move_again(_: HWND, _: u32, timer: usize, _: u32) {
    let mut at = [POINT::default()];
    // SAFETY: plain queries with valid out-pointers; the timer is the one that
    // called; posting to a window of this thread.
    unsafe {
        let _ = KillTimer(None, timer);
        let down = |key: VIRTUAL_KEY| GetKeyState(i32::from(key.0)) < 0;
        let dragging = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].into_iter().any(down);
        if dragging || GetCursorPos(&mut at[0]).is_err() {
            return;
        }
        let under = WindowFromPoint(at[0]);
        if under.0.is_null() || GetWindowThreadProcessId(under, None) != GetCurrentThreadId() {
            return;
        }
        MapWindowPoints(None, Some(under), &mut at);
        let at = LPARAM(((at[0].y as u16 as isize) << 16) | at[0].x as u16 as isize);
        let _ = PostMessageW(Some(under), WM_MOUSEMOVE, WPARAM(0), at);
    }
}

fn take_pressed(shared: &Win32Content, id: WidgetId) -> bool {
    shared
        .state
        .borrow_mut()
        .widgets
        .get_mut(&id.0)
        .is_some_and(|w| std::mem::take(&mut w.pressed))
}

fn is_hovered(shared: &Win32Content, id: WidgetId) -> bool {
    shared
        .state
        .borrow()
        .widgets
        .get(&id.0)
        .is_some_and(|w| w.hovered)
}

fn end_hover(shared: &Rc<Win32Content>, id: WidgetId, hwnd: HWND) {
    stop_poll(hwnd);
    let was = shared
        .state
        .borrow_mut()
        .widgets
        .get_mut(&id.0)
        .is_some_and(|w| std::mem::take(&mut w.hovered));
    if was {
        shared
            .shell
            .deliver_now(Event::HoverChanged { id, hovered: false });
    }
}

fn track_leave(hwnd: HWND) {
    let mut tme = TRACKMOUSEEVENT {
        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    // SAFETY: tme is fully initialized; hwnd is live.
    unsafe {
        let _ = TrackMouseEvent(&mut tme);
    }
}

fn start_poll(hwnd: HWND) {
    // SAFETY: hwnd is live; the timer dies with it.
    unsafe {
        SetTimer(Some(hwnd), HOVER_POLL_TIMER, HOVER_POLL_MS, None);
    }
}

fn stop_poll(hwnd: HWND) {
    // SAFETY: killing an absent timer is harmless.
    unsafe {
        let _ = KillTimer(Some(hwnd), HOVER_POLL_TIMER);
    }
}

/// The cursor is within `hwnd`'s window rectangle and `hwnd` is visible.
fn cursor_inside(hwnd: HWND) -> bool {
    let mut point = POINT::default();
    let mut rect = RECT::default();
    // SAFETY: plain queries with valid out-pointers.
    let ok = unsafe {
        IsWindowVisible(hwnd).as_bool()
            && GetCursorPos(&mut point).is_ok()
            && GetWindowRect(hwnd, &mut rect).is_ok()
    };
    ok && point.x >= rect.left
        && point.x < rect.right
        && point.y >= rect.top
        && point.y < rect.bottom
}

/// The pointer is over `hwnd` or what lies inside it: in its rectangle,
/// and not on another window that covers that spot (a sibling raised over
/// it, an overlay, another app's window), which has the pointer instead.
/// The window's own popups (a tooltip) do not count.
fn cursor_within(hwnd: HWND) -> bool {
    if !cursor_inside(hwnd) {
        return false;
    }
    let mut point = POINT::default();
    // SAFETY: plain queries; any handle is accepted.
    unsafe {
        if GetCursorPos(&mut point).is_err() {
            return true;
        }
        let under = WindowFromPoint(point);
        let root = GetAncestor(hwnd, GA_ROOT);
        let theirs = GetAncestor(under, GA_ROOT);
        let own_popup =
            theirs != root && GetWindow(theirs, GW_OWNER).is_ok_and(|owner| owner == root);
        under == hwnd || IsChild(hwnd, under).as_bool() || own_popup
    }
}

/// The window under the cursor is `hwnd` itself (not a control inside it).
fn cursor_on_self(hwnd: HWND) -> bool {
    let mut point = POINT::default();
    // SAFETY: plain queries.
    unsafe { GetCursorPos(&mut point).is_ok() && WindowFromPoint(point) == hwnd }
}

/// The button of a button message.
fn button_of(msg: u32) -> PointerButton {
    match msg {
        WM_RBUTTONDOWN | WM_RBUTTONUP => PointerButton::Secondary,
        WM_MBUTTONDOWN | WM_MBUTTONUP => PointerButton::Middle,
        _ => PointerButton::Primary,
    }
}

/// `MK_*` flags of a mouse message's wParam.
const MK_LBUTTON: usize = 0x0001;
const MK_RBUTTON: usize = 0x0002;
const MK_SHIFT: usize = 0x0004;
const MK_CONTROL: usize = 0x0008;
const MK_MBUTTON: usize = 0x0010;
const MK_XBUTTON1: usize = 0x0020;
const MK_XBUTTON2: usize = 0x0040;

/// The modifiers of a mouse message: Shift and Control from its wParam,
/// Alt and the Windows key from the thread's key state.
fn modifiers_of(wparam: WPARAM) -> Modifiers {
    // SAFETY: plain queries of this thread's key state.
    let down = |vk: u16| unsafe { GetKeyState(i32::from(vk)) } < 0;
    let mut m = Modifiers::NONE;
    if wparam.0 & MK_SHIFT != 0 {
        m |= Modifiers::SHIFT;
    }
    if wparam.0 & MK_CONTROL != 0 {
        m |= Modifiers::CONTROL;
    }
    if down(VK_MENU.0) {
        m |= Modifiers::ALT;
    }
    if down(VK_LWIN.0) || down(VK_RWIN.0) {
        m |= Modifiers::META;
    }
    m
}

/// Where a mouse message is, pixels: in the window, and on the screen. A window that goes
/// with the pointer, as the divider of a split view, has it at the same place in itself
/// each time.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Place {
    client: (i32, i32),
    screen: (i32, i32),
}

impl Place {
    fn of(hwnd: HWND, lparam: LPARAM) -> Self {
        let client = (signed_x(lparam), signed_y(lparam));
        let mut at = [POINT {
            x: client.0,
            y: client.1,
        }];
        // SAFETY: a live window, and a point to write to.
        unsafe { MapWindowPoints(Some(hwnd), None, &mut at) };
        let screen = (at[0].x, at[0].y);
        Self { client, screen }
    }
}

/// A mouse message's client position in logical points.
fn position_of(hwnd: HWND, lparam: LPARAM) -> (f32, f32) {
    // SAFETY: plain query on a live window.
    let dpi = match unsafe { GetDpiForWindow(hwnd) } {
        0 => 96,
        dpi => dpi,
    };
    let scale = 96.0 / dpi as f32;
    (
        signed_x(lparam) as f32 * scale,
        signed_y(lparam) as f32 * scale,
    )
}

fn send_pointer(
    shared: &Rc<Win32Content>,
    id: WidgetId,
    phase: PointerPhase,
    (x, y): (f32, f32),
    button: Option<PointerButton>,
    modifiers: Modifiers,
    click_count: u32,
) {
    let mut event = PointerEvent::new(id, phase, x, y);
    event.button = button;
    event.modifiers = modifiers;
    event.click_count = click_count;
    shared.shell.deliver_now(Event::Pointer(event));
}

/// A button going down on surface or shape `hwnd`: focus, and then the
/// press ([`take_press`]).
fn press(
    shared: &Rc<Win32Content>,
    hwnd: HWND,
    id: WidgetId,
    button: PointerButton,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    let began = Began::now(shared);
    let focusable = {
        let st = shared.state.borrow();
        st.widgets.get(&id.0)?.focusable && can_take_focus(&st, id)
    };
    if button == PointerButton::Primary && focusable {
        // SAFETY: hwnd is a live window of this thread.
        unsafe {
            let _ = SetFocus(Some(hwnd));
        }
    }
    take_press(shared, hwnd, id, button, wparam, lparam, began)
}

/// A press `hwnd` has no use for: if it takes no pointer input at all (only
/// the focus, say), the press is that of the widget beneath it that does, as `HeadlessUi::hit_test` says. The focus stays where it is. One
/// that is disabled has the press and does nothing with it, as Windows has it
/// for the window under the pointer. A
/// context menu takes no press: the release's default handling asks for the
/// menu nearest to the point, whichever widget captured the pointer.
fn press_through(
    shared: &Rc<Win32Content>,
    hwnd: HWND,
    id: WidgetId,
    button: PointerButton,
    wparam: WPARAM,
    lparam: LPARAM,
    began: Began,
) -> Option<LRESULT> {
    let mut at = [POINT {
        x: signed_x(lparam),
        y: signed_y(lparam),
    }];
    // SAFETY: a plain query on a live window.
    unsafe { MapWindowPoints(Some(hwnd), None, &mut at) };
    let (to, target) = {
        let st = shared.state.borrow();
        if takes_pointer(st.widgets.get(&id.0)?) {
            return None;
        }
        let to = beneath(&st, id, at[0], &takes_pointer)?;
        let w = st.widgets.get(&to.0)?;
        if !enabled(w.hwnd) {
            // It takes the press, and nothing comes of it.
            return Some(LRESULT(0));
        }
        if !w.clickable && w.pointer_mask == PointerMask::NONE {
            // A native control's, a table's: it does not get the press (no
            // message was sent to it), and nothing further down does.
            return None;
        }
        (to, w.hwnd)
    };
    let lparam = from_child(hwnd, target, lparam);
    take_press(shared, target, to, button, wparam, lparam, began)
}

/// A press on `hwnd`, which is there for its tooltip or cursor only: sent on
/// as Windows sends one on from a transparent window, but to the widget
/// `HeadlessUi::hit_test` names, or a surface above that one that takes the
/// focus. A native control beneath gets it only if `hwnd` is inside it (a
/// table's cell), as in [`press_through`].
fn press_beneath(
    shared: &Rc<Win32Content>,
    hwnd: HWND,
    id: WidgetId,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let mut at = [POINT {
        x: signed_x(lparam),
        y: signed_y(lparam),
    }];
    // SAFETY: a plain query on a live window.
    unsafe { MapWindowPoints(Some(hwnd), None, &mut at) };
    let receives = |w: &WidgetData| takes_pointer(w) || (w.focusable && enabled(w.hwnd));
    let target = {
        let st = shared.state.borrow();
        // What is inside had the press first, unless it is disabled: Windows
        // hands its input to its parent.
        let inside = document_children(&st, NativeParent::SurfaceContent(id));
        topmost(&st, &inside, at[0], &receives)
            .or_else(|| beneath(&st, id, at[0], &receives))
            .and_then(|to| st.widgets.get(&to.0))
            .map(|w| (w.kind, w.hwnd))
    };
    match target {
        Some((_, target)) if !enabled(target) => LRESULT(0),
        // The state is not borrowed: the target's own handling is next.
        Some((WidgetKind::Surface | WidgetKind::Shape, target)) => {
            send_on(hwnd, target, msg, wparam, lparam)
        }
        // SAFETY: a plain query on live windows.
        Some((_, target)) if !unsafe { IsChild(target, hwnd) }.as_bool() => LRESULT(0),
        // A table around it, or nothing but the window.
        _ => to_parent(hwnd, msg, wparam, lparam),
    }
}

/// Whether `hwnd` gets input: neither it nor a window it is in is disabled.
fn enabled(mut hwnd: HWND) -> bool {
    // SAFETY: plain queries on live windows.
    unsafe {
        let root = GetAncestor(hwnd, GA_ROOT);
        loop {
            if !IsWindowEnabled(hwnd).as_bool() {
                return false;
            }
            if hwnd == root {
                return true;
            }
            match GetParent(hwnd) {
                Ok(parent) if !parent.0.is_null() => hwnd = parent,
                _ => return true,
            }
        }
    }
}

/// Whether widget `w` takes the pointer, as `HeadlessUi::hit_test` has it.
fn takes_pointer(w: &WidgetData) -> bool {
    match w.kind {
        WidgetKind::Surface | WidgetKind::Shape => {
            w.clickable || w.pointer_mask != PointerMask::NONE
        }
        WidgetKind::Label
        | WidgetKind::Image
        | WidgetKind::Divider
        | WidgetKind::ProgressBar
        | WidgetKind::Scroll => false,
        _ => true,
    }
}

/// The widget `takes` accepts at screen point `at` beneath widget
/// `id`, which lets the pointer through: in what lies under it among its siblings,
/// then what they are in, and so on up. In document order, which says what
/// lies over what (`order.rs`: the z-order does not).
fn beneath(
    st: &ContentState,
    mut id: WidgetId,
    at: POINT,
    takes: &dyn Fn(&WidgetData) -> bool,
) -> Option<WidgetId> {
    loop {
        let parent = st.widgets.get(&id.0)?.parent;
        let siblings = document_children(st, parent);
        let under = siblings.iter().position(|s| *s == id).unwrap_or(0);
        if let Some(hit) = topmost(st, &siblings[..under], at, takes) {
            return Some(hit);
        }
        id = parent.container()?;
        if takes(st.widgets.get(&id.0)?) {
            return Some(id);
        }
    }
}

/// The topmost widget `takes` accepts at `at`, in or among
/// `siblings` (in document order: a later one lies over an earlier one).
fn topmost(
    st: &ContentState,
    siblings: &[WidgetId],
    at: POINT,
    takes: &dyn Fn(&WidgetData) -> bool,
) -> Option<WidgetId> {
    siblings.iter().rev().find_map(|id| {
        let w = st.widgets.get(&id.0)?;
        let mut rect = RECT::default();
        // SAFETY: plain queries with a valid out-pointer.
        let shown = unsafe {
            IsWindowVisible(w.hwnd).as_bool() && GetWindowRect(w.hwnd, &mut rect).is_ok()
        };
        if !shown || !contains(&rect, at) {
            return None;
        }
        let content = match w.kind {
            WidgetKind::Scroll => NativeParent::ScrollContent(*id),
            _ => NativeParent::SurfaceContent(*id),
        };
        topmost(st, &document_children(st, content), at, takes).or(takes(w).then_some(*id))
    })
}

fn contains(rect: &RECT, at: POINT) -> bool {
    at.x >= rect.left && at.x < rect.right && at.y >= rect.top && at.y < rect.bottom
}

/// `Down` and the capture with `PRESS`, and the press of a clickable
/// surface.
fn take_press(
    shared: &Rc<Win32Content>,
    hwnd: HWND,
    id: WidgetId,
    button: PointerButton,
    wparam: WPARAM,
    lparam: LPARAM,
    began: Began,
) -> Option<LRESULT> {
    let place = Place::of(hwnd, lparam);
    let (clickable, mask, busy) = {
        let st = shared.state.borrow();
        let w = st.widgets.get(&id.0)?;
        (
            w.clickable,
            w.pointer_mask,
            w.capture.is_some() || w.pressed,
        )
    };
    if busy {
        // Another button during a capture: not reported, the capture stays.
        return Some(LRESULT(0));
    }
    let reports = mask.contains(PointerMask::PRESS);
    let clicks = button == PointerButton::Primary && clickable;
    if !reports && !clicks {
        return press_through(shared, hwnd, id, button, wparam, lparam, began);
    }
    if !began.goes_on(shared, hwnd) {
        return Some(LRESULT(0));
    }
    let at = position_of(hwnd, lparam);
    let count = {
        let mut st = shared.state.borrow_mut();
        let w = st.widgets.get_mut(&id.0)?;
        w.pressed = clicks;
        if reports {
            w.capture = Some(button);
            w.last_pointer = at;
            // SAFETY: plain system queries.
            let limits = unsafe {
                (
                    GetDoubleClickTime(),
                    GetSystemMetrics(SM_CXDOUBLECLK),
                    GetSystemMetrics(SM_CYDOUBLECLK),
                )
            };
            // SAFETY: plain query of the message being processed.
            let time = unsafe { GetMessageTime() } as u32;
            w.last_move = Some(place);
            let code = match button {
                PointerButton::Primary => 0,
                PointerButton::Secondary => 1,
                _ => 2,
            };
            w.clicks.press(time, place.client, code, limits)
        } else {
            0
        }
    };
    if reports {
        shared.unheard_press.set(Some(id));
    }
    // SAFETY: hwnd is live; the capture is released on the button-up.
    unsafe {
        SetCapture(hwnd);
    }
    capture_cursor(shared, id);
    // What held the pointer before was told that it does no more, and the app's
    // answer may have taken it from this one too: then there is no press.
    let held = reports && {
        let st = shared.state.borrow();
        st.widgets
            .get(&id.0)
            .is_some_and(|w| w.capture == Some(button))
    };
    if held {
        send_pointer(
            shared,
            id,
            PointerPhase::Down,
            at,
            Some(button),
            modifiers_of(wparam),
            count,
        );
    } else if reports {
        shared.unheard_press.set(None);
    }
    Some(LRESULT(0))
}

/// A button released on (or captured by) `hwnd`: `Up` for the capturing
/// button, then `Clicked` for a clickable surface's primary press that
/// ends over it. Whether the release was the widget's.
fn release(
    shared: &Rc<Win32Content>,
    hwnd: HWND,
    id: WidgetId,
    button: PointerButton,
    wparam: WPARAM,
    lparam: LPARAM,
) -> bool {
    let began = Began::now(shared);
    // On the screen: the `Up`'s handler may move the surface.
    let mut point = [POINT {
        x: signed_x(lparam),
        y: signed_y(lparam),
    }];
    // SAFETY: a plain query on a live window.
    unsafe { MapWindowPoints(Some(hwnd), None, &mut point) };
    let (captured, pressed, count, done) = {
        let mut st = shared.state.borrow_mut();
        let Some(w) = st.widgets.get_mut(&id.0) else {
            return false;
        };
        let captured = w.capture == Some(button);
        if captured {
            w.capture = None;
        }
        let pressed = button == PointerButton::Primary && std::mem::take(&mut w.pressed);
        (
            captured,
            pressed,
            w.clicks.current(),
            w.capture.is_none() && !w.pressed,
        )
    };
    if done {
        // SAFETY: plain capture calls on this thread. The widget's state
        // is already clear, so the WM_CAPTURECHANGED this sends cancels
        // nothing.
        unsafe {
            if GetCapture() == hwnd {
                let _ = ReleaseCapture();
            }
        }
    }
    if !captured && !pressed {
        return false;
    }
    let at = position_of(hwnd, lparam);
    if captured {
        send_pointer(
            shared,
            id,
            PointerPhase::Up,
            at,
            Some(button),
            modifiers_of(wparam),
            count,
        );
    }
    if pressed {
        // The widget as the `Up`'s handler left it: a click is on what is
        // still under the pointer.
        let now = (shared.state.borrow().widgets.get(&id.0))
            .filter(|w| w.clickable && !w.hidden)
            .map(|w| w.hwnd);
        let clicks = now.is_some_and(|hwnd| {
            let mut rect = RECT::default();
            // SAFETY: plain queries; rect is valid for writes. Hidden
            // ancestors hide the surface too.
            let shown = unsafe {
                IsWindowVisible(hwnd).as_bool() && GetWindowRect(hwnd, &mut rect).is_ok()
            };
            shown && contains(&rect, point[0]) && began.goes_on(shared, hwnd)
        });
        if clicks {
            shared.shell.deliver_now(Event::Clicked { id });
        }
    }
    true
}

/// A move over (or captured by) `hwnd`: `Move` with `DRAG` during the
/// widget's capture, or with `HOVER` while no button is down.
fn pointer_move(
    shared: &Rc<Win32Content>,
    hwnd: HWND,
    id: WidgetId,
    wparam: WPARAM,
    lparam: LPARAM,
) {
    let at = position_of(hwnd, lparam);
    let seen = Some(Place::of(hwnd, lparam));
    let buttons = MK_LBUTTON | MK_RBUTTON | MK_MBUTTON | MK_XBUTTON1 | MK_XBUTTON2;
    let report = {
        let mut st = shared.state.borrow_mut();
        let Some(w) = st.widgets.get_mut(&id.0) else {
            return;
        };
        if std::mem::replace(&mut w.last_move, seen) == seen {
            // Windows repeats WM_MOUSEMOVE for a pointer that did not move
            // (a window appearing under it, a capture change, a synthetic
            // move after a real one).
            return;
        }
        let report = match w.capture {
            Some(button) => w
                .pointer_mask
                .contains(PointerMask::DRAG)
                .then_some(Some(button)),
            None => (wparam.0 & buttons == 0
                && !w.hidden
                && w.pointer_mask.contains(PointerMask::HOVER))
            .then_some(None),
        };
        if report.is_some() {
            w.last_pointer = at;
        }
        report
    };
    if let Some(button) = report {
        if button.is_some() {
            capture_cursor(shared, id);
        }
        send_pointer(
            shared,
            id,
            PointerPhase::Move,
            at,
            button,
            modifiers_of(wparam),
            0,
        );
    }
}

/// End widget `id`'s capture with `Cancel` at the last position, if it
/// holds one.
fn cancel_capture(shared: &Rc<Win32Content>, id: WidgetId) {
    let ended = {
        let mut st = shared.state.borrow_mut();
        st.widgets
            .get_mut(&id.0)
            .and_then(|w| w.capture.take().map(|b| (b, w.last_pointer)))
    };
    if let Some((button, at)) = ended {
        send_pointer(
            shared,
            id,
            PointerPhase::Cancel,
            at,
            Some(button),
            Modifiers::NONE,
            0,
        );
    }
}

/// After a `Hidden(true)`: end the press and capture of every widget no
/// longer visible (itself or an ancestor hidden), with `Cancel`.
pub(super) fn capture_hidden(shared: &Rc<Win32Content>) {
    // SAFETY: plain query on a live window.
    end_held(shared, |_, hwnd| {
        !unsafe { IsWindowVisible(hwnd) }.as_bool()
    });
}

/// Top-level `window` was deactivated: end the press and capture of every
/// widget in it, with `Cancel`. Windows keeps a capture across activating
/// another window of the same thread, which would leave a drag running
/// that the user can no longer end with the button they hold.
pub(super) fn window_deactivated(shared: &Rc<Win32Content>, window: HWND) {
    end_held(shared, |_, hwnd| {
        // SAFETY: a plain query on live windows.
        unsafe { GetAncestor(hwnd, GA_ROOT) == window }
    });
}

/// End the press and capture, with `Cancel`, of every widget holding one
/// for which `end` says so.
fn end_held(shared: &Rc<Win32Content>, end: impl Fn(WidgetId, HWND) -> bool) {
    let held: Vec<(WidgetId, HWND)> = shared
        .state
        .borrow()
        .widgets
        .iter()
        .filter(|(_, w)| w.capture.is_some() || w.pressed)
        .map(|(id, w)| (WidgetId(*id), w.hwnd))
        .collect();
    for (id, hwnd) in held {
        if !end(id, hwnd) {
            continue;
        }
        let ended = {
            let mut st = shared.state.borrow_mut();
            st.widgets.get_mut(&id.0).map(|w| {
                w.pressed = false;
                w.capture.take().map(|b| (b, w.last_pointer))
            })
        };
        // SAFETY: plain capture calls on this thread; the state is clear,
        // so the WM_CAPTURECHANGED this sends cancels nothing more.
        unsafe {
            if GetCapture() == hwnd {
                let _ = ReleaseCapture();
            }
        }
        if let Some(Some((button, at))) = ended {
            send_pointer(
                shared,
                id,
                PointerPhase::Cancel,
                at,
                Some(button),
                Modifiers::NONE,
                0,
            );
        }
    }
}

/// The system cursor for `kind`; `None` for `Default` (the window's own).
fn system_cursor(kind: CursorKind) -> Option<windows::core::PCWSTR> {
    Some(match kind {
        CursorKind::Default => return None,
        CursorKind::PointingHand | CursorKind::Grab => IDC_HAND,
        CursorKind::Text => IDC_IBEAM,
        CursorKind::Crosshair => IDC_CROSS,
        CursorKind::Move | CursorKind::Grabbing => IDC_SIZEALL,
        CursorKind::ResizeHorizontal => IDC_SIZEWE,
        CursorKind::ResizeVertical => IDC_SIZENS,
        CursorKind::NotAllowed => IDC_NO,
        _ => IDC_ARROW,
    })
}

fn show_cursor(kind: CursorKind) -> bool {
    let Some(name) = system_cursor(kind) else {
        return false;
    };
    // SAFETY: stock cursor ids; shared cursors are never destroyed.
    unsafe {
        if let Ok(cursor) = LoadCursorW(None, name) {
            SetCursor(Some(cursor));
            return true;
        }
    }
    false
}

/// During widget `id`'s capture, show its cursor (no `WM_SETCURSOR` comes).
fn capture_cursor(shared: &Win32Content, id: WidgetId) {
    let cursor = shared
        .state
        .borrow()
        .widgets
        .get(&id.0)
        .and_then(|w| w.cursor);
    if let Some(kind) = cursor {
        show_cursor(kind);
    }
}

/// The cursor of the nearest widget, from `under` (the window under the
/// pointer) up, that set one.
pub(super) fn cursor_for(shared: &Win32Content, under: HWND) -> Option<CursorKind> {
    let st = shared.state.borrow();
    let mut hwnd = under;
    while !hwnd.0.is_null() {
        if let Some(id) = st.widget_ids.get(&key(hwnd)) {
            if let Some(kind) = st.widgets.get(&id.0).and_then(|w| w.cursor) {
                return Some(kind);
            }
        }
        // SAFETY: plain query; a top-level window has no parent (null).
        hwnd = unsafe { GetParent(hwnd) }.unwrap_or_default();
    }
    None
}

/// `WM_SETCURSOR` on a top-level window, for the window `under` the
/// pointer in its client area: the nearest widget's cursor, if it set one
/// other than `Default`.
pub(super) fn set_cursor(shared: &Win32Content, under: HWND) -> Option<LRESULT> {
    let kind = cursor_for(shared, under)?;
    show_cursor(kind).then_some(LRESULT(1))
}

/// Send mouse message `msg` on `hwnd` to its parent, with the position
/// in the parent's client coordinates; the parent's answer.
fn to_parent(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: a plain query on a live window.
    match unsafe { GetParent(hwnd) } {
        Ok(parent) => send_on(hwnd, parent, msg, wparam, lparam),
        Err(_) => LRESULT(0),
    }
}

/// Send mouse message `msg` on `hwnd` to window `to`, with the position in
/// its client coordinates; its answer.
fn send_on(hwnd: HWND, to: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
    let lparam = from_child(hwnd, to, lparam);
    // SAFETY: a live window of this thread.
    unsafe { SendMessageW(to, msg, Some(wparam), Some(lparam)) }
}

/// A mouse message's position in `hwnd`, in client coordinates of `around`.
fn from_child(hwnd: HWND, around: HWND, lparam: LPARAM) -> LPARAM {
    let mut point = [POINT {
        x: signed_x(lparam),
        y: signed_y(lparam),
    }];
    // SAFETY: a plain query on live windows.
    unsafe { MapWindowPoints(Some(hwnd), Some(around), &mut point) };
    let packed = (point[0].x as u16 as u32) | ((point[0].y as u16 as u32) << 16);
    LPARAM(packed as isize)
}

/// Whether the client point in `lparam` is over a disabled child window of
/// `hwnd` (input Windows passed up to `hwnd` from it).
fn on_disabled_child(hwnd: HWND, lparam: LPARAM) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        ChildWindowFromPointEx, CWP_SKIPINVISIBLE, CWP_SKIPTRANSPARENT,
    };
    let point = POINT {
        x: (lparam.0 & 0xffff) as i16 as i32,
        y: ((lparam.0 >> 16) & 0xffff) as i16 as i32,
    };
    // SAFETY: plain queries on a live window and its children.
    unsafe {
        let child = ChildWindowFromPointEx(hwnd, point, CWP_SKIPINVISIBLE | CWP_SKIPTRANSPARENT);
        !child.0.is_null() && child != hwnd && !IsWindowEnabled(child).as_bool()
    }
}

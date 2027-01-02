//! A finger that pulls what scrolls: one rule for all of it, in one place.
//!
//! Windows tells a pull from a tap by itself, for a window that asks: as a finger lands
//! it asks the window under it which pulls it wants (`WM_GESTURENOTIFY`), and then sends
//! either the pull (`WM_GESTURE`), with its swing after the finger has left, or what the
//! mouse would do. So what is under a finger that scrolls hears of no press. Both
//! messages come up from window to window to the top-level one, and here:
//!
//! * the pull goes to the innermost of what is round the finger that has more than it
//!   shows, and only in the directions that it has more in;
//! * what pulls by itself (a slider, a divider, a scroll indicator) keeps the finger, and
//!   so does a text area for a pull sideways, which selects;
//! * what does not pull gets the finger as the mouse, as before.

use std::cell::Cell;
use std::rc::Rc;

use aluminium_core::protocol::{WidgetId, WidgetKind};

use super::table::input::{self as table, Scroll};
use super::util::key;
use super::Win32Content;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINTS};
use windows::Win32::UI::Input::Touch::{
    CloseGestureInfoHandle, GetGestureInfo, SetGestureConfig, GESTURECONFIG, GESTUREINFO,
    GESTURENOTIFYSTRUCT, GID_PAN, HGESTUREINFO,
};
use windows::Win32::UI::WindowsAndMessaging::{GetParent, WM_GESTURE, WM_GESTURENOTIFY};

// The `windows` crate has none of these (`winuser.h`): what a window wants of a pull,
const GC_PAN: u32 = 0x1;
const GC_PAN_WITH_SINGLE_FINGER_VERTICALLY: u32 = 0x2;
const GC_PAN_WITH_SINGLE_FINGER_HORIZONTALLY: u32 = 0x4;
const GC_PAN_WITH_GUTTER: u32 = 0x8;
const GC_PAN_WITH_INERTIA: u32 = 0x10;
// and where in it a message is.
const GF_BEGIN: u32 = 0x1;
const GF_END: u32 = 0x4;

/// What a finger pulls.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Pulled {
    Table(WidgetId),
    Scroll(WidgetId),
    /// A text area, which goes by whole lines: the pixels since the last one.
    Lines(WidgetId, i32),
}

/// In which directions something has more than it shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) struct Ways {
    pub(super) down: bool,
    pub(super) along: bool,
}

/// The finger is on what pulls by itself.
pub(super) struct Kept;

/// What the finger that is down pulls, or the last one's swing.
#[derive(Clone, Copy)]
pub(super) struct Pull {
    of: Pulled,
    /// Where the finger was last, pixels.
    at: POINTS,
    ways: Ways,
}

/// What is round window `at` that a finger can pull, and in which directions.
fn pulled_from(
    shared: &Rc<Win32Content>,
    mut at: HWND,
    point: POINTS,
) -> Result<Option<(Pulled, Ways)>, Kept> {
    while !at.is_invalid() {
        if let Some((id, ways)) = table::pulls(shared, at, (point.x.into(), point.y.into()))? {
            if ways != Ways::default() {
                return Ok(Some((Pulled::Table(id), ways)));
            }
        }
        let widget = {
            let st = shared.try_state().map_err(|_| Kept)?;
            if super::overlay_scroll::scrolled_by(&st, at).is_some() {
                return Err(Kept);
            }
            let id = st.widget_ids.get(&key(at)).copied();
            id.and_then(|id| Some((id, st.widgets.get(&id.0)?.kind)))
        };
        match widget {
            Some((id, WidgetKind::Scroll)) => {
                let more = super::frames::snapshot_scroll(shared, id).is_some_and(|s| s.3 > 0);
                if more {
                    let ways = Ways {
                        down: true,
                        along: false,
                    };
                    return Ok(Some((Pulled::Scroll(id), ways)));
                }
            }
            Some((
                _,
                WidgetKind::Slider
                | WidgetKind::LogView
                | WidgetKind::SplitView
                | WidgetKind::WebView
                | WidgetKind::CellGrid,
            )) => return Err(Kept),
            // Sideways a finger selects there.
            Some((id, WidgetKind::TextArea)) => {
                let more = super::overlay_scroll::has_more_lines(shared, id);
                let ways = Ways {
                    down: more,
                    along: false,
                };
                return more
                    .then_some(Some((Pulled::Lines(id, 0), ways)))
                    .ok_or(Kept);
            }
            _ => {}
        }
        // SAFETY: a plain query.
        at = unsafe { GetParent(at) }.unwrap_or_default();
    }
    Ok(None)
}

/// `WM_GESTURENOTIFY`: a finger lands on a window in a top-level one.
pub(super) fn lands(shared: &Rc<Win32Content>, lparam: LPARAM) {
    // SAFETY: what the message points at, for its length.
    let Some(told) = (unsafe { (lparam.0 as *const GESTURENOTIFYSTRUCT).as_ref() }) else {
        return;
    };
    let (target, at) = (told.hwndTarget, told.ptsLocation);
    shared.pull.set(None);
    if !super::set_aside::in_reach(shared, target) {
        return;
    }
    let Ok(pulled) = pulled_from(shared, target, at) else {
        return;
    };
    let ways = pulled.map_or(Ways::default(), |(_, ways)| ways);
    shared
        .pull
        .set(pulled.map(|(of, ways)| Pull { of, at, ways }));
    ask(target, ways);
}

/// Ask for the pulls in `ways` that a finger on window `target` makes. In the others it
/// goes on as the mouse.
fn ask(target: HWND, ways: Ways) {
    let any = ways != Ways::default();
    let all = [
        (any, GC_PAN),
        (any, GC_PAN_WITH_INERTIA),
        (ways.down && ways.along, GC_PAN_WITH_GUTTER),
        (ways.down, GC_PAN_WITH_SINGLE_FINGER_VERTICALLY),
        (ways.along, GC_PAN_WITH_SINGLE_FINGER_HORIZONTALLY),
    ];
    let of = |want: bool| {
        let chosen = all.iter().filter(|(wanted, _)| *wanted == want);
        chosen.fold(0, |flags, (_, flag)| flags | flag)
    };
    let config = GESTURECONFIG {
        dwID: GID_PAN,
        dwWant: of(true),
        dwBlock: of(false),
    };
    // SAFETY: a live window of this thread, and one setting. Without it the finger goes
    // on as the mouse.
    let _ = unsafe {
        SetGestureConfig(
            target,
            0,
            &[config],
            std::mem::size_of::<GESTURECONFIG>() as u32,
        )
    };
}

/// `WM_GESTURE`: the finger pulls, or its swing goes on. `None`: it is not ours.
pub(super) fn pulls(shared: &Rc<Win32Content>, lparam: LPARAM) -> Option<LRESULT> {
    let pull = shared.pull.get()?;
    let (now, by) = step(pull.at, lparam)?;
    shared.pull.set(now.map(|at| Pull { at, ..pull }));
    let down = if pull.ways.down { by.1 } else { 0 };
    let along = if pull.ways.along { by.0 } else { 0 };
    go(shared, pull.of, down, along);
    Some(LRESULT(0))
}

/// How far what a finger pulls goes with the message of `lparam`, pixels along and down,
/// and where the finger is now; nowhere once the pull is over. It was at `last`. `None`:
/// it is no pull.
fn step(last: POINTS, lparam: LPARAM) -> Option<(Option<POINTS>, (i32, i32))> {
    let handle = HGESTUREINFO(lparam.0 as *mut _);
    let mut told = GESTUREINFO {
        cbSize: std::mem::size_of::<GESTUREINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: the message's own handle, and a sized place to write to.
    unsafe { GetGestureInfo(handle, &mut told) }.ok()?;
    if told.dwID != GID_PAN.0 {
        return None;
    }
    // SAFETY: what is used here is closed here.
    let _ = unsafe { CloseGestureInfoHandle(handle) };
    let at = told.ptsLocation;
    let by = (
        i32::from(last.x) - i32::from(at.x),
        i32::from(last.y) - i32::from(at.y),
    );
    // The first one is at the place that it is a pull from.
    let by = if told.dwFlags & GF_BEGIN == 0 {
        by
    } else {
        (0, 0)
    };
    Some(((told.dwFlags & GF_END == 0).then_some(at), by))
}

thread_local! {
    /// Where the finger that pulls in a popup was last, pixels.
    static IN_POPUP: Cell<Option<POINTS>> = const { Cell::new(None) };
}

/// The same for a popup that scrolls up and down by itself (an open menu, a drawn
/// alert), which has `more` than it shows: the pixels it goes down with this message.
/// `None`: the message goes on to Windows.
pub(super) fn in_popup(msg: u32, lparam: LPARAM, more: impl FnOnce() -> bool) -> Option<i32> {
    match msg {
        WM_GESTURENOTIFY => {
            // SAFETY: what the message points at, for its length.
            let told = unsafe { (lparam.0 as *const GESTURENOTIFYSTRUCT).as_ref() }?;
            let ways = Ways {
                down: more(),
                along: false,
            };
            IN_POPUP.set(ways.down.then_some(told.ptsLocation));
            ask(told.hwndTarget, ways);
            None
        }
        WM_GESTURE => {
            let (now, (_, down)) = step(IN_POPUP.get()?, lparam)?;
            IN_POPUP.set(now);
            Some(down)
        }
        _ => None,
    }
}

/// What was pulled goes `down` and `along` by so many pixels, if it is there and in
/// reach: a dialog may have come over it.
fn go(shared: &Rc<Win32Content>, of: Pulled, down: i32, along: i32) {
    let behind = |id| match shared.try_state() {
        Ok(st) => super::widget_keys::behind_modal(&st, id),
        Err(_) => true,
    };
    match of {
        Pulled::Table(id) => {
            if table::in_reach(shared, id) {
                let scale = f64::from(super::table::table_dpi(shared, id)) / 96.0;
                if down != 0 {
                    table::scroll(shared, id, Scroll::By(f64::from(down) / scale));
                }
                if along != 0 {
                    table::scroll(shared, id, Scroll::SidewaysBy(f64::from(along) / scale));
                }
            }
        }
        Pulled::Lines(id, rest) => {
            if behind(id) {
                return;
            }
            let rest = super::overlay_scroll::scroll_lines(shared, id, rest + down);
            if let Some(pull) = shared.pull.get().filter(|pull| pull.of == of) {
                let of = Pulled::Lines(id, rest);
                shared.pull.set(Some(Pull { of, ..pull }));
            }
        }
        Pulled::Scroll(id) => {
            let now = super::frames::snapshot_scroll(shared, id);
            if let Some((offset, ..)) = now.filter(|_| !behind(id) && down != 0) {
                super::frames::scroll_to(shared, id, offset + down);
            }
        }
    }
}

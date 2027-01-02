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
//! * what pulls by itself (a slider, a text area, a divider, a scroll indicator) keeps
//!   the finger;
//! * what does not pull gets the finger as the mouse, as before.

use std::rc::Rc;

use aluminium_core::protocol::{WidgetId, WidgetKind};

use super::table::input::{self as table, Scroll};
use super::util::key;
use super::Win32Content;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, POINTS};
use windows::Win32::UI::Input::Touch::{
    CloseGestureInfoHandle, GetGestureInfo, SetGestureConfig, GESTURECONFIG, GESTUREINFO,
    GESTURENOTIFYSTRUCT, GID_PAN, HGESTUREINFO,
};
use windows::Win32::UI::WindowsAndMessaging::{GetParent, GetPropW, SetPropW};

// The `windows` crate has none of these (`winuser.h`): what a window wants of a pull,
const GC_PAN: u32 = 0x1;
const GC_PAN_WITH_SINGLE_FINGER_VERTICALLY: u32 = 0x2;
const GC_PAN_WITH_SINGLE_FINGER_HORIZONTALLY: u32 = 0x4;
const GC_PAN_WITH_GUTTER: u32 = 0x8;
const GC_PAN_WITH_INERTIA: u32 = 0x10;
// and where in it a message is.
const GF_BEGIN: u32 = 0x1;
const GF_END: u32 = 0x4;

/// On a window that was asked for pulls.
const ASKED: PCWSTR = w!("AluminiumPullsAsked");

/// What a finger pulls.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Pulled {
    Table(WidgetId),
    Scroll(WidgetId),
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
                | WidgetKind::TextArea
                | WidgetKind::LogView
                | WidgetKind::SplitView
                | WidgetKind::WebView
                | WidgetKind::CellGrid,
            )) => return Err(Kept),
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
    let in_reach = super::set_aside::in_reach(shared, target);
    let pulled = match in_reach.then(|| pulled_from(shared, target, at)) {
        Some(Ok(pulled)) => pulled,
        // The finger is not ours, and a window keeps what it was asked for an earlier
        // one: it is asked for no pull. One that was never asked is as Windows has it,
        // which a log view scrolls by.
        // SAFETY: a plain query on a live window.
        None | Some(Err(Kept)) => match unsafe { GetPropW(target, ASKED) }.is_invalid() {
            true => return,
            false => None,
        },
    };
    let ways = pulled.map_or(Ways::default(), |(_, ways)| ways);
    shared
        .pull
        .set(pulled.map(|(of, ways)| Pull { of, at, ways }));
    let all = [
        (pulled.is_some(), GC_PAN),
        (pulled.is_some(), GC_PAN_WITH_INERTIA),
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
    // SAFETY: a live window of this thread, a mark that is never followed and goes with it, and
    // one setting. Without that the finger goes on as the mouse.
    unsafe {
        let _ = SetPropW(target, ASKED, Some(HANDLE(std::ptr::dangling_mut())));
        let _ = SetGestureConfig(
            target,
            0,
            &[config],
            std::mem::size_of::<GESTURECONFIG>() as u32,
        );
    }
}

/// `WM_GESTURE`: the finger pulls, or its swing goes on. `None`: it is not ours.
pub(super) fn pulls(shared: &Rc<Win32Content>, lparam: LPARAM) -> Option<LRESULT> {
    let pull = shared.pull.get()?;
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
    let (flags, at) = (told.dwFlags, told.ptsLocation);
    let over = flags & GF_END != 0;
    shared.pull.set((!over).then_some(Pull { at, ..pull }));
    // The first one is at the place that it is a pull from.
    if flags & GF_BEGIN == 0 {
        let by = (
            i32::from(pull.at.x) - i32::from(at.x),
            i32::from(pull.at.y) - i32::from(at.y),
        );
        let (down, along) = (
            if pull.ways.down { by.1 } else { 0 },
            if pull.ways.along { by.0 } else { 0 },
        );
        go(shared, pull.of, down, along);
    }
    Some(LRESULT(0))
}

/// What was pulled goes `down` and `along` by so many pixels, if it is there and in
/// reach: a dialog may have come over it.
fn go(shared: &Rc<Win32Content>, of: Pulled, down: i32, along: i32) {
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
        Pulled::Scroll(id) => {
            let behind = match shared.try_state() {
                Ok(st) => super::widget_keys::behind_modal(&st, id),
                Err(_) => true,
            };
            let now = super::frames::snapshot_scroll(shared, id);
            if let Some((offset, ..)) = now.filter(|_| !behind && down != 0) {
                super::frames::scroll_to(shared, id, offset + down);
            }
        }
    }
}

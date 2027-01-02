//! Windows' pan gesture, as the content and the popups use it: asking for the pulls of
//! a finger, and how far each message of one goes. What a finger in the content pulls is
//! in `fingers.rs`.

use std::cell::Cell;

use windows::Win32::Foundation::{HWND, LPARAM, POINTS};
use windows::Win32::UI::Input::Touch::{
    CloseGestureInfoHandle, GetGestureInfo, SetGestureConfig, GESTURECONFIG, GESTUREINFO,
    GESTURENOTIFYSTRUCT, GID_PAN, HGESTUREINFO,
};
use windows::Win32::UI::WindowsAndMessaging::{WM_GESTURE, WM_GESTURENOTIFY};

// The `windows` crate has none of these (`winuser.h`): what a window wants of a pull,
const GC_PAN: u32 = 0x1;
const GC_PAN_WITH_SINGLE_FINGER_VERTICALLY: u32 = 0x2;
const GC_PAN_WITH_SINGLE_FINGER_HORIZONTALLY: u32 = 0x4;
const GC_PAN_WITH_GUTTER: u32 = 0x8;
const GC_PAN_WITH_INERTIA: u32 = 0x10;
// and where in it a message is.
const GF_BEGIN: u32 = 0x1;
const GF_END: u32 = 0x4;

/// In which directions something has more than it shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) struct Ways {
    pub(super) down: bool,
    pub(super) along: bool,
}

/// Ask for the pulls in `ways` that a finger on window `target` makes. In the others it
/// goes on as the mouse.
pub(super) fn ask(target: HWND, ways: Ways) {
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

/// A finger that is down, or its swing after it.
#[derive(Clone, Copy)]
pub(super) struct Finger {
    /// Where it was last, pixels.
    at: POINTS,
    pulls: bool,
}

impl Finger {
    /// It lands.
    pub(super) fn lands(at: POINTS) -> Self {
        Self { at, pulls: false }
    }
}

/// How far what `finger` pulls goes with the message of `lparam`, pixels along and down,
/// and the finger now; none once the pull is over. `None`: it is no pull.
///
/// A finger that lands while an earlier one's swing goes on ends that, and Windows says so
/// only after it has told of the landing. So nothing counts for it before its own pull
/// begins.
pub(super) fn step(finger: Finger, lparam: LPARAM) -> Option<(Option<Finger>, (i32, i32))> {
    let last = finger.at;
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
    let begins = told.dwFlags & GF_BEGIN != 0;
    if !begins && !finger.pulls {
        return Some((Some(finger), (0, 0)));
    }
    // The first one is at the place that it is a pull from.
    let by = if begins { (0, 0) } else { by };
    let now = Finger { at, pulls: true };
    Some(((told.dwFlags & GF_END == 0).then_some(now), by))
}

thread_local! {
    /// The finger in a popup, and that window. It can close or go before Windows tells of
    /// the end.
    static IN_POPUP: Cell<Option<(HWND, Finger)>> = const { Cell::new(None) };
}

fn in_window(popup: HWND) -> Option<Finger> {
    let (window, finger) = IN_POPUP.get()?;
    (window == popup).then_some(finger)
}

/// Whether a finger pulls in window `popup`, or its swing goes on.
pub(super) fn pulls_in_popup(popup: HWND) -> bool {
    in_window(popup).is_some_and(|finger| finger.pulls)
}

/// Window `popup` has closed or opens: no finger pulls in it.
pub(super) fn leaves_popup(popup: HWND) {
    if in_window(popup).is_some() {
        IN_POPUP.set(None);
    }
}

/// A finger in window `popup`, which scrolls up and down by itself (an open menu, a drawn
/// alert), which has `more` than it shows: the pixels it goes down with this message.
/// `None`: the message goes on to Windows.
pub(super) fn in_popup(
    popup: HWND,
    msg: u32,
    lparam: LPARAM,
    more: impl FnOnce() -> bool,
) -> Option<i32> {
    match msg {
        WM_GESTURENOTIFY => {
            // SAFETY: what the message points at, for its length.
            let told = unsafe { (lparam.0 as *const GESTURENOTIFYSTRUCT).as_ref() }?;
            let ways = Ways {
                down: more(),
                along: false,
            };
            IN_POPUP.set(ways.down.then(|| (popup, Finger::lands(told.ptsLocation))));
            ask(told.hwndTarget, ways);
            None
        }
        WM_GESTURE => {
            let (now, (_, down)) = step(in_window(popup)?, lparam)?;
            IN_POPUP.set(now.map(|finger| (popup, finger)));
            Some(down)
        }
        _ => None,
    }
}

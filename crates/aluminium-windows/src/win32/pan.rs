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

/// How far what a finger pulls goes with the message of `lparam`, pixels along and down,
/// and where the finger is now; nowhere once the pull is over. It was at `last`. `None`:
/// it is no pull.
pub(super) fn step(last: POINTS, lparam: LPARAM) -> Option<(Option<POINTS>, (i32, i32))> {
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

/// A finger in a popup that scrolls up and down by itself (an open menu, a drawn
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

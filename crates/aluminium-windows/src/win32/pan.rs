//! Windows' pan gesture, as the content and the popups use it: asking for the pulls of
//! a finger, and how far each message of one goes. What a finger in the content pulls is
//! in `fingers.rs`.

use std::cell::Cell;

#[cfg(test)]
use windows::Win32::UI::WindowsAndMessaging::WM_LBUTTONDOWN;

use windows::Win32::Foundation::{HWND, LPARAM, POINT, POINTS};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Input::Touch::{
    CloseGestureInfoHandle, GetGestureInfo, SetGestureConfig, GESTURECONFIG, GESTUREINFO,
    GESTURENOTIFYSTRUCT, GID_PAN, HGESTUREINFO,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetMessageExtraInfo, GetMessageTime, IsWindowVisible, MSG, WM_GESTURE, WM_GESTURENOTIFY,
    WM_MOUSEFIRST, WM_MOUSELAST, WM_POINTERDOWN,
};

// The `windows` crate has none of these (`winuser.h`): what a window wants of a pull,
const GC_PAN: u32 = 0x1;
const GC_PAN_WITH_SINGLE_FINGER_VERTICALLY: u32 = 0x2;
const GC_PAN_WITH_SINGLE_FINGER_HORIZONTALLY: u32 = 0x4;
const GC_PAN_WITH_GUTTER: u32 = 0x8;
const GC_PAN_WITH_INERTIA: u32 = 0x10;
// and where in it a message is.
const GF_BEGIN: u32 = 0x1;
const GF_END: u32 = 0x4;
// What `GetMessageExtraInfo` says of a mouse message that Windows made of a pen or a
// finger ("System Events and Mouse Messages").
const FROM_POINTER_MASK: u32 = 0xFFFF_FF00;
const FROM_POINTER: u32 = 0xFF51_5700;
const FROM_TOUCH: u32 = 0x80;
const POINTER_MESSAGE_FLAG_PRIMARY: u32 = 0x2000;

/// A swing that Windows has not told of for so many milliseconds is over. It tells of one
/// each frame, and a slow frame takes a few tenths of a second.
const STILL_TOLD: i32 = 1000;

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
    /// The window that it came down on.
    on: HWND,
    /// Where it was last, pixels.
    at: POINTS,
    pulls: bool,
    /// What it pulls is at its end, and rests there while Windows still tells of a swing.
    at_end: bool,
    /// When Windows told of it last, milliseconds.
    told: i32,
}

/// The time of the message taken from the queue last, milliseconds.
fn now() -> i32 {
    // SAFETY: a plain query.
    unsafe { GetMessageTime() }
}

impl Finger {
    /// It lands.
    pub(super) fn lands(on: HWND, at: POINTS) -> Self {
        Self {
            on,
            at,
            pulls: false,
            at_end: false,
            told: now(),
        }
    }

    /// What it pulls was to go on by a pixel, a line or a choice at least, and did or not.
    pub(super) fn went(self, went: bool) -> Self {
        Self {
            at_end: !went,
            ..self
        }
    }

    /// What it pulls still moves. Windows says nothing of a swing's end if the window has
    /// gone that the finger came down on, as in a row that went out of view.
    pub(super) fn swings(self) -> bool {
        // SAFETY: a plain query, also of a window that has gone.
        let there = unsafe { IsWindowVisible(self.on) }.as_bool();
        let told = now().wrapping_sub(self.told) < STILL_TOLD;
        (there || true) && told && self.pulls && !self.at_end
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
    let now = Finger {
        at,
        pulls: true,
        told: now(),
        ..finger
    };
    Some(((told.dwFlags & GF_END == 0).then_some(now), by))
}

thread_local! {
    /// The finger in a popup, and that window. It can close or go before Windows tells of
    /// the end.
    static IN_POPUP: Cell<Option<(HWND, Finger)>> = const { Cell::new(None) };
    /// The finger that is down, or was last, only stopped what still swung.
    static ONLY_STOPS: Cell<bool> = const { Cell::new(false) };
}

/// A finger has landed, and `stops` the swing of what is under it: nothing is pressed by
/// it, whatever it goes on to do.
pub(super) fn landed(stops: bool) {
    ONLY_STOPS.set(stops);
}

/// Whether `msg`, just taken from the queue, is the mouse's as Windows makes it of a
/// finger that only stopped a swing. It goes to nobody. Those of a mouse or a pen do.
pub(super) fn is_only_a_stop(msg: &MSG) -> bool {
    if msg.message == WM_POINTERDOWN {
        // The next finger, of which its window hears after this.
        if (msg.wParam.0 >> 16) as u32 & POINTER_MESSAGE_FLAG_PRIMARY != 0 {
            ONLY_STOPS.set(false);
        }
        return false;
    }
    if !ONLY_STOPS.get() || !(WM_MOUSEFIRST..=WM_MOUSELAST).contains(&msg.message) {
        return false;
    }
    // SAFETY: a plain query, of the message taken last.
    let of_touch = is_of_touch(unsafe { GetMessageExtraInfo() }.0 as u32);
    #[cfg(test)]
    if of_touch && msg.message == WM_LBUTTONDOWN {
        DROPPED.set(DROPPED.get() + 1);
    }
    of_touch
}

/// Whether Windows says by `extra` that it made a mouse message of a finger.
pub(super) fn is_of_touch(extra: u32) -> bool {
    extra & FROM_POINTER_MASK == FROM_POINTER && extra & FROM_TOUCH != 0
}

#[cfg(test)]
thread_local! {
    static DROPPED: Cell<u32> = const { Cell::new(0) };
}

/// How many presses of a finger went to nobody.
#[cfg(test)]
pub(super) fn dropped() -> u32 {
    DROPPED.get()
}

fn in_window(popup: HWND) -> Option<Finger> {
    let (window, finger) = IN_POPUP.get()?;
    (window == popup).then_some(finger)
}

/// Window `popup` has closed or opens: no finger pulls in it.
pub(super) fn leaves_popup(popup: HWND) {
    if in_window(popup).is_some() {
        IN_POPUP.set(None);
    }
}

/// What is where a finger lands in a popup.
pub(super) struct Under {
    /// The popup has more than it shows, and a pull from there scrolls it.
    pub(super) more: bool,
    /// It is what scrolls.
    pub(super) scrolls: bool,
}

/// A finger in window `popup`, which scrolls up and down by itself (an open menu, a drawn
/// alert, the choices of a `Select`): what is `under` a point of its client area, and how
/// it goes down by so many pixels, as [`Finger::went`] has it. `None`: the message goes on
/// to Windows.
pub(super) fn in_popup(
    popup: HWND,
    msg: u32,
    lparam: LPARAM,
    under: impl FnOnce(POINT) -> Under,
    scroll: impl FnOnce(i32) -> Option<bool>,
) -> Option<()> {
    match msg {
        WM_GESTURENOTIFY => {
            // SAFETY: what the message points at, for its length.
            let told = unsafe { (lparam.0 as *const GESTURENOTIFYSTRUCT).as_ref() }?;
            let mut at = POINT {
                x: told.ptsLocation.x.into(),
                y: told.ptsLocation.y.into(),
            };
            // SAFETY: a live window, and a point to write to.
            let _ = unsafe { ScreenToClient(popup, &mut at) };
            let under = under(at);
            landed(under.scrolls && in_window(popup).is_some_and(Finger::swings));
            let ways = Ways {
                down: under.more,
                along: false,
            };
            IN_POPUP.set(
                ways.down
                    .then(|| (popup, Finger::lands(told.hwndTarget, told.ptsLocation))),
            );
            ask(told.hwndTarget, ways);
            None
        }
        WM_GESTURE => {
            let (now, (_, down)) = step(in_window(popup)?, lparam)?;
            IN_POPUP.set(now.map(|finger| (popup, finger)));
            let went = if down != 0 { scroll(down) } else { None };
            if let (Some(finger), Some(went)) = (in_window(popup), went) {
                IN_POPUP.set(Some((popup, finger.went(went))));
            }
            Some(())
        }
        _ => None,
    }
}

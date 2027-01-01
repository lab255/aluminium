//! Which modifier keys were down as the pointer did something.
//!
//! The pointer and the keyboard reach the thread of the windows by two ways, and after
//! the app was busy one may be ahead of the other. The keys as they are when an event of
//! the pointer is handed out may so be those of a later moment: the Ctrl of a second
//! click, pressed after a first one that had none. So the last changes of these keys are
//! kept with their times, and the keys of an event are those at its own time.
//! Plain Rust, tested on every system, but for what asks Windows.

use std::collections::VecDeque;

use aluminium_core::protocol::Modifiers;

/// A change of a modifier key.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Change {
    /// When, in milliseconds as messages count them: round and round.
    time: u32,
    /// What was down before it.
    before: Modifiers,
}

/// More than fit into any time that an app is busy for.
const KEPT: usize = 64;
/// What is further back than this is not by the same clock.
const LONG_AGO: u32 = 60_000;

#[derive(Default)]
pub struct Keys(VecDeque<Change>);

/// How long after `since` `time` is, if it is.
fn after(time: u32, since: u32) -> Option<u32> {
    let way = time.wrapping_sub(since);
    (way != 0 && way <= u32::MAX / 2).then_some(way)
}

impl Keys {
    /// A key went down or up at `time`, and `before` was down until then.
    pub fn changed(&mut self, time: u32, before: Modifiers) {
        if self.0.len() == KEPT {
            self.0.pop_front();
        }
        self.0.push_back(Change { time, before });
    }

    /// What was down at `time`, if it is `down` at `now`.
    pub fn at(&self, time: u32, now: u32, down: Modifiers) -> Modifiers {
        let is_recent = |time: u32| after(now, time).is_none_or(|ago| ago <= LONG_AGO);
        if !is_recent(time) {
            return down;
        }
        let mut later = self.0.iter().filter(|change| is_recent(change.time));
        let first = later.find(|change| after(change.time, time).is_some());
        first.map_or(down, |change| change.before)
    }
}

#[cfg(target_os = "windows")]
pub use windows_only::*;

#[cfg(target_os = "windows")]
mod windows_only {
    use std::cell::RefCell;

    use aluminium_core::protocol::Modifiers;
    use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::System::WindowsProgramming::{
        QueryInterruptTime, QueryInterruptTimePrecise,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyState, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        MSG, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
    };

    use super::Keys;
    use crate::bindings::IPointerPoint;
    use crate::xaml::Result;

    thread_local! {
        /// The keyboard is the thread's too.
        static KEYS: RefCell<Keys> = RefCell::default();
    }

    fn modifier(key: VIRTUAL_KEY) -> Option<Modifiers> {
        Some(match key {
            VK_SHIFT => Modifiers::SHIFT,
            VK_CONTROL => Modifiers::CONTROL,
            VK_MENU => Modifiers::ALT,
            VK_LWIN | VK_RWIN => Modifiers::META,
            _ => return None,
        })
    }

    /// Those that the messages of this thread have pressed so far, but for `one`.
    fn down_beside(one: Modifiers) -> Modifiers {
        let keys = [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN].into_iter();
        // SAFETY: a plain query.
        let down = keys.filter(|key| unsafe { GetKeyState(i32::from(key.0)) } < 0);
        down.filter_map(modifier)
            .filter(|modifier| *modifier != one)
            .fold(Modifiers::NONE, |all, one| all | one)
    }

    /// A message of the loop, before it is delivered.
    pub fn see(msg: &MSG) {
        let is_down = match msg.message {
            WM_KEYDOWN | WM_SYSKEYDOWN => true,
            WM_KEYUP | WM_SYSKEYUP => false,
            _ => return,
        };
        let Some(key) = modifier(VIRTUAL_KEY(msg.wParam.0 as u16)) else {
            return;
        };
        // The same bit in both: whether it was down before.
        let was_down = msg.lParam.0 & (1 << 30) != 0;
        if is_down == was_down {
            return;
        }
        let beside = down_beside(key);
        let before = if was_down { beside | key } else { beside };
        KEYS.with_borrow_mut(|keys| keys.changed(msg.time, before));
    }

    /// The time of `point` as messages count it, and now.
    fn times(point: &IPointerPoint) -> Result<(u32, u32)> {
        let stamp = point.Timestamp()? as i64;
        let (mut count, mut each_second) = (0, 0);
        // The tick goes on by some milliseconds at once, together with the coarse time.
        // Read in the middle of that, the two would be of different steps.
        let (tick, coarse, now) = loop {
            // SAFETY: plain queries of the system's clocks.
            unsafe {
                let tick = GetTickCount();
                // Neither fails on any Windows that has WinUI.
                let _ = QueryPerformanceCounter(&mut count);
                let _ = QueryPerformanceFrequency(&mut each_second);
                let (coarse, now) = (QueryInterruptTime(), QueryInterruptTimePrecise());
                if GetTickCount() == tick {
                    break (tick, coarse, now);
                }
            }
        };
        let count = (i128::from(count) * 1_000_000 / i128::from(each_second.max(1))) as i64;
        // In microseconds since `tick`.
        let since = (now as i64 - coarse as i64) / 10 - (count - stamp);
        let time = tick.wrapping_add(since.div_euclid(1000) as u32);
        Ok((time, tick))
    }

    /// What was down at the time of `point`, if it is `down` now.
    pub fn at(point: &IPointerPoint, down: Modifiers) -> Result<Modifiers> {
        let (time, now) = times(point)?;
        Ok(KEYS.with_borrow(|keys| keys.at(time, now, down)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Modifiers = Modifiers::NONE;
    const CONTROL: Modifiers = Modifiers::CONTROL;
    const SHIFT: Modifiers = Modifiers::SHIFT;

    /// Ctrl from 100 to 200, and Shift from 300 on.
    fn keys(from: u32) -> Keys {
        let mut keys = Keys::default();
        keys.changed(from.wrapping_add(100), NONE);
        keys.changed(from.wrapping_add(200), CONTROL);
        keys.changed(from.wrapping_add(300), NONE);
        keys
    }

    #[test]
    fn an_event_has_the_keys_of_its_own_time() {
        // Also where the count begins again.
        for from in [0, 1_000_000, u32::MAX - 150] {
            let keys = keys(from);
            let at = |time: u32| keys.at(from.wrapping_add(time), from.wrapping_add(400), SHIFT);
            let found = [0, 99, 100, 199, 200, 299, 300, 400].map(at);
            let hoped = [NONE, NONE, CONTROL, CONTROL, NONE, NONE, SHIFT, SHIFT];
            assert_eq!(found, hoped, "from {from}");
        }
    }

    #[test]
    fn a_time_by_another_clock_has_the_keys_of_now() {
        let keys = keys(1_000_000);
        let now = 1_000_400;
        // Long ago, and still to come.
        assert_eq!(keys.at(0, now, SHIFT), SHIFT);
        assert_eq!(keys.at(now + 5_000, now, SHIFT), SHIFT);
        // So has a change of a key.
        let mut keys = keys;
        keys.changed(0, CONTROL);
        assert_eq!(keys.at(now - 50, now, SHIFT), SHIFT);
    }

    #[test]
    fn the_last_changes_are_kept() {
        let mut keys = Keys::default();
        for n in 0..1000 {
            keys.changed(1000 + n, if n % 2 == 0 { NONE } else { CONTROL });
        }
        assert_eq!(keys.0.len(), KEPT);
        assert_eq!(keys.at(1990, 2000, NONE), CONTROL);
        assert_eq!(keys.at(1991, 2000, NONE), NONE);
    }
}

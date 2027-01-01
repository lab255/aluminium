//! The pointer and the wheel, as the system's own input: XAML follows nothing
//! else. So the window has to be in front, and no other one over the point.

use std::time::{Duration, Instant};

use aluminium_core::protocol::{Modifiers, PointerButton, WidgetId, WindowId};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, GetWindowRect, SM_CXSCREEN, SM_CYSCREEN,
};

use super::{WinUiTestDriver, SETTLE};

type Done = Result<(), String>;

/// How long the wheel may take to move something, and that to come to rest.
const WHEEL_STARTS: Duration = Duration::from_millis(600);
const WHEEL_ENDS: Duration = Duration::from_secs(5);
/// What stays where it is for so long is at rest: several of XAML's frames.
const AT_REST: Duration = Duration::from_millis(120);

/// The buttons that are held down, and in which window.
#[derive(Default)]
pub(super) struct Pointer {
    held: Vec<PointerButton>,
    window: Option<WindowId>,
}

impl Drop for Pointer {
    /// The next program would start with them held.
    fn drop(&mut self) {
        let _ = self.let_go();
    }
}

impl Pointer {
    fn let_go(&mut self) -> Done {
        self.window = None;
        let held = std::mem::take(&mut self.held);
        held.into_iter()
            .try_for_each(|held| send(&[button(held, false)]))
    }
}

fn send(inputs: &[INPUT]) -> Done {
    // SAFETY: whole INPUT structures.
    let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
    match sent as usize == inputs.len() {
        true => Ok(()),
        false => Err("Windows did not take the input".into()),
    }
}

fn mouse(flags: MOUSE_EVENT_FLAGS) -> MOUSEINPUT {
    MOUSEINPUT {
        dwFlags: flags,
        ..Default::default()
    }
}

fn input(mi: MOUSEINPUT) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi },
    }
}

fn button(button: PointerButton, down: bool) -> INPUT {
    input(mouse(match (button, down) {
        (PointerButton::Secondary, true) => MOUSEEVENTF_RIGHTDOWN,
        (PointerButton::Secondary, false) => MOUSEEVENTF_RIGHTUP,
        (PointerButton::Middle, true) => MOUSEEVENTF_MIDDLEDOWN,
        (PointerButton::Middle, false) => MOUSEEVENTF_MIDDLEUP,
        (_, true) => MOUSEEVENTF_LEFTDOWN,
        (_, false) => MOUSEEVENTF_LEFTUP,
    }))
}

fn screen() -> (i32, i32) {
    // SAFETY: plain queries.
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}

/// To a point of the screen, in pixels: an event with the place in it, as a
/// drag of XAML's does not follow `SetCursorPos`.
fn move_to((x, y): (i32, i32)) -> Done {
    let (width, height) = screen();
    let part = |v: i32, of: i32| (v * 65536 + 32768) / of.max(1);
    send(&[input(MOUSEINPUT {
        dx: part(x, width),
        dy: part(y, height),
        ..mouse(MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE)
    })])
}

fn keys(modifiers: Modifiers, up: bool) -> Done {
    let all = [
        (Modifiers::SHIFT, VK_SHIFT),
        (Modifiers::CONTROL, VK_CONTROL),
        (Modifiers::ALT, VK_MENU),
        (Modifiers::META, VK_LWIN),
    ];
    let held = all.into_iter().filter(|(one, _)| modifiers.contains(*one));
    let inputs: Vec<_> = held
        .map(|(_, key)| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: key,
                    dwFlags: match up {
                        true => KEYEVENTF_KEYUP,
                        false => KEYBD_EVENT_FLAGS(0),
                    },
                    ..Default::default()
                },
            },
        })
        .collect();
    match inputs.is_empty() {
        true => Ok(()),
        false => send(&inputs),
    }
}

impl WinUiTestDriver {
    pub(super) fn press_pointer(
        &mut self,
        window: WindowId,
        at: (f32, f32),
        which: PointerButton,
        modifiers: Modifiers,
    ) -> Done {
        self.at_with(window, at, modifiers, Some((which, true)))
    }

    pub(super) fn release_pointer(
        &mut self,
        window: WindowId,
        at: (f32, f32),
        which: PointerButton,
        modifiers: Modifiers,
    ) -> Done {
        self.at_with(window, at, modifiers, Some((which, false)))
    }

    pub(super) fn move_pointer(
        &mut self,
        window: WindowId,
        at: (f32, f32),
        modifiers: Modifiers,
    ) -> Done {
        self.at_with(window, at, modifiers, None)
    }

    /// The pointer to `at` in `window`, and the button there. While one is held
    /// it may go anywhere.
    fn at_with(
        &mut self,
        window: WindowId,
        at: (f32, f32),
        modifiers: Modifiers,
        which: Option<(PointerButton, bool)>,
    ) -> Done {
        let drags = !self.pointer.held.is_empty();
        let to = self.shell.on_screen(window, at, !drags)?;
        // What came to the front by that is active before the input comes.
        self.settle();
        // XAML learns where a window is now with the next picture of the screen.
        // SAFETY: a plain call, which waits for that.
        let _ = unsafe { DwmFlush() };
        keys(modifiers, false)?;
        let done = move_to(to).and_then(|()| match which {
            Some((which, down)) => {
                self.pointer.held.retain(|held| *held != which);
                if down {
                    self.pointer.held.push(which);
                    self.pointer.window = Some(window);
                }
                send(&[button(which, down)])
            }
            None => Ok(()),
        });
        self.settle();
        let ended = keys(modifiers, true);
        if !modifiers.is_empty() {
            self.settle();
        }
        done.and(ended)
    }

    /// The system takes the pointer from what holds it in `window`; a press in
    /// another window goes on.
    pub(super) fn take_pointer(&mut self, window: WindowId) -> Done {
        let Some(of) = self.content.window(window) else {
            return Err(format!("no window {}", window.0));
        };
        if self.pointer.window != Some(window) {
            return Ok(());
        }
        of.let_go();
        self.settle();
        self.pointer.let_go()?;
        self.settle();
        Ok(())
    }

    pub(super) fn hover(&mut self, id: WidgetId, inside: bool) -> Done {
        if !inside {
            self.park_pointer()?;
            self.settle();
            return Ok(());
        }
        let (window, at) = self.middle_of(id)?;
        self.move_pointer(window, at, Modifiers::NONE)
    }

    /// The pointer to a corner of the screen that is in none of the windows.
    pub(super) fn park_pointer(&mut self) -> Done {
        let windows = self.shell.windows().into_iter();
        let covered: Vec<_> = windows
            .filter_map(|window| self.shell.window_hwnd(window))
            .filter_map(|hwnd| {
                let mut rect = RECT::default();
                // SAFETY: a plain query of a live window.
                let asked = unsafe { GetWindowRect(hwnd, &mut rect) };
                asked.ok().map(|()| rect)
            })
            .collect();
        let (right, bottom) = screen();
        let corners = [
            (0, 0),
            (right - 1, 0),
            (0, bottom - 1),
            (right - 1, bottom - 1),
        ];
        let is_free = |(x, y): &(i32, i32)| {
            let mut covered = covered.iter();
            !covered.any(|r| (r.left..r.right).contains(x) && (r.top..r.bottom).contains(y))
        };
        let corner = corners.into_iter().find(is_free);
        move_to(corner.ok_or("the windows cover the whole screen")?)
    }

    /// Turn the wheel over `at` in `window`, up for a positive number of
    /// `notches`, until what that scrolls is at rest: XAML scrolls smoothly.
    pub fn wheel(&mut self, window: WindowId, at: (f32, f32), notches: i32) -> Done {
        self.turn_wheel(window, at, notches * 120)
    }

    /// The same by any part of a notch, which is 120.
    pub(super) fn turn_wheel(&mut self, window: WindowId, at: (f32, f32), delta: i32) -> Done {
        self.move_pointer(window, at, Modifiers::NONE)?;
        let before = self.scrolled(window);
        send(&[input(MOUSEINPUT {
            mouseData: delta as u32,
            ..mouse(MOUSEEVENTF_WHEEL)
        })])?;
        let start = Instant::now();
        let mut last = (before.clone(), start);
        loop {
            self.shell.pump(SETTLE);
            let now = self.scrolled(window);
            if now != last.0 {
                last = (now, Instant::now());
            }
            let moved = last.0 != before;
            let rests = last.1.elapsed() >= AT_REST;
            if (moved && rests) || (!moved && start.elapsed() >= WHEEL_STARTS) {
                return Ok(());
            }
            if start.elapsed() >= WHEEL_ENDS {
                return Err("what the wheel scrolls does not come to rest".into());
            }
        }
    }
}

//! Win32: [`Win32TestDriver`] as a scenario driver.
//!
//! The driver does not expose its window handles, so this finds them the
//! way any Win32 client would: the top-level windows of this thread with
//! the backend's window class (`AluminiumWindow`). Each one seen for the
//! first time is assigned the next window id, in the order the core
//! creates windows; scenarios open their windows one at a time, so the
//! mapping is exact.

use super::hooks::{hooked_methods, DriverHooks};
use crate::driver::{TestDriverExt, WindowReadback};
use crate::scenario::WindowAction;
use aluminium_core::inspect::{BackendTestDriver, NativeAction, WidgetSnapshot};
use aluminium_core::{App, HeuristicMeasurer, WidgetId, WindowId};
use aluminium_windows::Win32TestDriver;
use std::cell::RefCell;
use std::time::Duration;
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumThreadWindows, GetClassNameW, GetClientRect, GetWindowRect, GetWindowTextLengthW,
    GetWindowTextW, IsWindow, IsWindowVisible, PostMessageW, SetWindowPos, SC_CLOSE,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, WM_SYSCOMMAND,
};

impl DriverHooks for Win32TestDriver {}

/// The Win32 driver, with window actions through the top-level `HWND`.
pub struct NativeDriver {
    pub driver: Win32TestDriver,
    /// Window handles by window id, in discovery order (see the module
    /// docs).
    windows: RefCell<Vec<isize>>,
}

/// Start `app` on Win32 with the headless text measurer.
pub fn launch(app: App) -> Result<NativeDriver, String> {
    let mut driver =
        Win32TestDriver::with_measurer(app, HeuristicMeasurer).map_err(|e| e.to_string())?;
    super::start_light!(driver);
    driver.pump(super::STARTUP);
    let native = NativeDriver {
        driver,
        windows: RefCell::new(Vec::new()),
    };
    native.discover();
    Ok(native)
}

unsafe extern "system" fn collect(hwnd: HWND, found: LPARAM) -> BOOL {
    // SAFETY: `found` is the `Vec` passed by `discover`, alive for the call.
    let found = unsafe { &mut *(found.0 as *mut Vec<isize>) };
    let mut class = [0u16; 64];
    // SAFETY: the buffer is valid for its length.
    let len = unsafe { GetClassNameW(hwnd, &mut class) } as usize;
    if String::from_utf16_lossy(&class[..len]) == "AluminiumWindow" {
        found.push(hwnd.0 as isize);
    }
    BOOL(1)
}

impl NativeDriver {
    /// Record top-level backend windows not seen before.
    fn discover(&self) {
        let mut found: Vec<isize> = Vec::new();
        // SAFETY: the callback only reads window classes; `found` outlives
        // the call.
        unsafe {
            let _ = EnumThreadWindows(
                GetCurrentThreadId(),
                Some(collect),
                LPARAM(&mut found as *mut Vec<isize> as isize),
            );
        }
        // EnumThreadWindows lists in z-order; new windows keep the order
        // the handles were created in, which handle values do not give, so
        // each step may add at most one window unambiguously.
        let mut known = self.windows.borrow_mut();
        for hwnd in found {
            if !known.contains(&hwnd) {
                known.push(hwnd);
            }
        }
    }

    fn hwnd(&self, window: WindowId) -> Option<HWND> {
        self.discover();
        let index = (window.0 as usize).checked_sub(1)?;
        let raw = *self.windows.borrow().get(index)?;
        let hwnd = HWND(raw as *mut _);
        // SAFETY: plain query; a destroyed handle reports false.
        unsafe { IsWindow(Some(hwnd)) }.as_bool().then_some(hwnd)
    }
}

fn scale_of(hwnd: HWND) -> f32 {
    // SAFETY: plain query on a live window.
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 {
        1.0
    } else {
        dpi as f32 / 96.0
    }
}

impl BackendTestDriver for NativeDriver {
    fn pump(&mut self, max: Duration) {
        self.driver.pump(max);
    }
    fn snapshot(&self, id: WidgetId) -> Option<WidgetSnapshot> {
        self.driver.snapshot(id)
    }
    fn perform(&mut self, id: WidgetId, action: NativeAction) {
        self.driver.perform(id, action);
        self.discover();
    }
}

impl TestDriverExt for NativeDriver {
    /// Resize the outer window so the client area gets the requested size
    /// (`SetWindowPos`, which sends `WM_SIZE` as a user's drag does), and
    /// close with the system menu's Close command (`WM_SYSCOMMAND` /
    /// `SC_CLOSE`), which is what the close button sends.
    fn perform_window(&mut self, window: WindowId, action: &WindowAction) {
        let Some(hwnd) = self.hwnd(window) else {
            return;
        };
        match action {
            WindowAction::Resize { width, height } => {
                let scale = scale_of(hwnd);
                let (mut outer, mut client) = (RECT::default(), RECT::default());
                // SAFETY: plain queries and a resize on a live window of
                // this thread.
                unsafe {
                    let _ = GetWindowRect(hwnd, &mut outer);
                    let _ = GetClientRect(hwnd, &mut client);
                    let extra_w = (outer.right - outer.left) - (client.right - client.left);
                    let extra_h = (outer.bottom - outer.top) - (client.bottom - client.top);
                    let w = (width * scale).round() as i32 + extra_w;
                    let h = (height * scale).round() as i32 + extra_h;
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        0,
                        0,
                        w,
                        h,
                        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            WindowAction::RequestClose => {
                // SAFETY: posting to a live window of this thread.
                unsafe {
                    let _ = PostMessageW(
                        Some(hwnd),
                        WM_SYSCOMMAND,
                        WPARAM(SC_CLOSE as usize),
                        LPARAM(0),
                    );
                }
            }
        }
    }

    fn window(&self, window: WindowId) -> WindowReadback {
        let Some(hwnd) = self.hwnd(window) else {
            return WindowReadback::Native {
                title: String::new(),
                width: 0.0,
                height: 0.0,
                open: false,
            };
        };
        let scale = scale_of(hwnd);
        let mut client = RECT::default();
        // SAFETY: plain queries on a live window; the buffer is valid for
        // its length.
        let (title, open) = unsafe {
            let _ = GetClientRect(hwnd, &mut client);
            let len = GetWindowTextLengthW(hwnd).max(0) as usize;
            let mut buffer = vec![0u16; len + 1];
            let copied = GetWindowTextW(hwnd, &mut buffer).max(0) as usize;
            (
                String::from_utf16_lossy(&buffer[..copied]),
                IsWindowVisible(hwnd).as_bool(),
            )
        };
        WindowReadback::Native {
            title,
            width: (client.right - client.left) as f32 / scale,
            height: (client.bottom - client.top) as f32 / scale,
            open,
        }
    }

    fn advance(&mut self, ms: u64) {
        let deadline = std::time::Instant::now() + Duration::from_millis(ms);
        while std::time::Instant::now() < deadline {
            self.driver.pump(deadline - std::time::Instant::now());
        }
        self.discover();
    }

    hooked_methods!(driver);
}

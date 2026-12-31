//! The desktop as a user and another process have it: input, captures,
//! windows, UI Automation, memory. For the probes only.
#![allow(dead_code)]

use std::ffi::c_void;
use std::time::Duration;

use windows::core::{BOOL, HSTRING};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BitBlt, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject,
    GetDC, GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, CAPTUREBLT,
    DIB_RGB_COLORS, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ,
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

type Outcome = Result<(), Box<dyn std::error::Error>>;

// --- input ------------------------------------------------------------------

fn send(inputs: &[INPUT]) {
    // SAFETY: whole INPUT structures.
    let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        println!("SendInput sent {sent} of {}", inputs.len());
    }
}

fn key_input(key: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                wScan: scan,
                dwFlags: flags,
                ..Default::default()
            },
        },
    }
}

pub fn key_with(key: VIRTUAL_KEY, modifier: Option<VIRTUAL_KEY>) {
    let up = KEYEVENTF_KEYUP;
    let none = KEYBD_EVENT_FLAGS(0);
    // SAFETY: a plain query. Some input methods read the key's place.
    let place = |key: VIRTUAL_KEY| unsafe { MapVirtualKeyW(key.0.into(), MAPVK_VK_TO_VSC) } as u16;
    let mut inputs = Vec::new();
    inputs.extend(modifier.map(|m| key_input(m, place(m), none)));
    inputs.push(key_input(key, place(key), none));
    inputs.push(key_input(key, place(key), up));
    inputs.extend(modifier.map(|m| key_input(m, place(m), up)));
    send(&inputs);
}

/// Type `text` as characters.
pub fn type_text(text: &str) {
    for unit in text.encode_utf16() {
        let none = VIRTUAL_KEY(0);
        send(&[
            key_input(none, unit, KEYEVENTF_UNICODE),
            key_input(none, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
        ]);
        std::thread::sleep(Duration::from_millis(15));
    }
}

pub fn click(at: POINT) {
    press(at);
    release();
}

pub fn press(at: POINT) {
    // SAFETY: plain queries and pointer input on a test machine.
    unsafe {
        let _ = SetCursorPos(at.x, at.y);
    }
    std::thread::sleep(Duration::from_millis(40));
    send(&[button(MOUSEEVENTF_MOVE), button(MOUSEEVENTF_LEFTDOWN)]);
    std::thread::sleep(Duration::from_millis(40));
}

pub fn release() {
    send(&[button(MOUSEEVENTF_LEFTUP)]);
}

fn button(flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: flags,
                ..Default::default()
            },
        },
    }
}

/// The wheel, in notches towards the user, over `at`.
pub fn wheel(at: POINT, notches: i32) {
    // SAFETY: pointer input on a test machine.
    unsafe {
        let _ = SetCursorPos(at.x, at.y);
    }
    send(&[INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: MOUSEEVENTF_WHEEL,
                mouseData: (-120 * notches) as u32,
                ..Default::default()
            },
        },
    }]);
}

pub fn to_screen(hwnd: HWND, x: i32, y: i32) -> POINT {
    let mut at = POINT { x, y };
    // SAFETY: `at` is valid for writes.
    unsafe {
        let _ = ClientToScreen(hwnd, &mut at);
    }
    at
}

pub fn post(hwnd: HWND, message: u32) {
    // SAFETY: a message without pointers.
    unsafe {
        let _ = PostMessageW(Some(hwnd), message, WPARAM(0), LPARAM(0));
    }
}

/// Press OK in the message box titled `title`.
pub fn press_ok(title: &str) {
    // Not its button's command: the only button of a box is "cancel".
    // SAFETY: a message without pointers.
    unsafe {
        match FindWindowW(windows::core::w!("#32770"), &HSTRING::from(title)) {
            Ok(dialog) => {
                let _ = PostMessageW(Some(dialog), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            Err(error) => println!("no message box {title:?}: {error}"),
        }
    }
}

// --- the process -------------------------------------------------------------

pub fn module_path(name: &str) -> String {
    let mut path = [0u16; 1024];
    // SAFETY: `path` is valid for writes.
    unsafe {
        match GetModuleHandleW(&HSTRING::from(name)) {
            Ok(module) => {
                let n = GetModuleFileNameW(Some(module), &mut path) as usize;
                String::from_utf16_lossy(&path[..n])
            }
            Err(_) => "not loaded".into(),
        }
    }
}

/// Private bytes and working set of a process, in MB.
pub fn memory_of(pid: u32) -> (u64, u64) {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
    // SAFETY: the structure and its size are valid for writes.
    unsafe {
        if let Ok(process) = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, false, pid) {
            let _ = GetProcessMemoryInfo(
                process,
                (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX)
                    .cast::<PROCESS_MEMORY_COUNTERS>(),
                size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            );
            let _ = CloseHandle(process);
        }
    }
    (
        counters.PrivateUsage as u64 >> 20,
        counters.WorkingSetSize as u64 >> 20,
    )
}

pub fn private_mb() -> u64 {
    // SAFETY: plain query.
    memory_of(unsafe { GetCurrentProcessId() }).0
}

// --- windows -----------------------------------------------------------------

fn describe(hwnd: HWND) -> String {
    let mut class = [0u16; 128];
    let mut r = RECT::default();
    // SAFETY: buffers are valid for writes.
    unsafe {
        let n = GetClassNameW(hwnd, &mut class) as usize;
        let _ = GetWindowRect(hwnd, &mut r);
        format!(
            "{} ({},{})-({},{}){}",
            String::from_utf16_lossy(&class[..n]),
            r.left,
            r.top,
            r.right,
            r.bottom,
            if IsWindowVisible(hwnd).as_bool() {
                ""
            } else {
                " hidden"
            }
        )
    }
}

unsafe extern "system" fn collect(hwnd: HWND, list: LPARAM) -> BOOL {
    // SAFETY: `list` is the `Vec` its caller passed.
    unsafe { (*(list.0 as *mut Vec<HWND>)).push(hwnd) };
    true.into()
}

/// This process's windows, each with its children.
pub fn print_windows(when: &str) {
    let mut all: Vec<HWND> = Vec::new();
    let mut mine: Vec<HWND> = Vec::new();
    // SAFETY: the callbacks run before the calls return.
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut all as *mut _ as isize));
        for hwnd in all {
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == GetCurrentProcessId() && IsWindowVisible(hwnd).as_bool() {
                mine.push(hwnd);
            }
        }
        for hwnd in mine {
            println!("RESULT windows, {when}: {}", describe(hwnd));
            let mut inside: Vec<HWND> = Vec::new();
            let _ = EnumChildWindows(
                Some(hwnd),
                Some(collect),
                LPARAM(&mut inside as *mut _ as isize),
            );
            for hwnd in inside {
                println!("RESULT windows, {when}:   {}", describe(hwnd));
            }
        }
    }
}

/// The whole screen, as a BMP file in `PROBE_OUT` (or here).
pub fn capture_screen(name: &str) -> Outcome {
    let folder = std::env::var_os("PROBE_OUT").unwrap_or_else(|| ".".into());
    // SAFETY: plain queries.
    let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    let pixels = read_screen(POINT::default(), w, h)?;
    let mut file = Vec::with_capacity(54 + pixels.len());
    file.extend(b"BM");
    file.extend((54 + pixels.len() as u32).to_le_bytes());
    file.extend([0; 4]);
    file.extend(54u32.to_le_bytes());
    file.extend(40u32.to_le_bytes());
    file.extend(w.to_le_bytes());
    file.extend((-h).to_le_bytes());
    file.extend([1, 0, 32, 0]);
    file.extend([0; 24]);
    file.extend(pixels);
    std::fs::write(std::path::Path::new(&folder).join(name), file)?;
    Ok(())
}

/// The screen's pixels from `at`, `w` by `h`: rows of blue, green, red and
/// an unused byte. One copy, where `GetPixel` takes a frame for each pixel.
pub fn read_screen(at: POINT, w: i32, h: i32) -> windows::core::Result<Vec<u8>> {
    // SAFETY: GDI objects made and freed here; `pixels` has room for the
    // rows asked for.
    unsafe {
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(memory, bitmap.into());
        BitBlt(
            memory,
            0,
            0,
            w,
            h,
            Some(screen),
            at.x,
            at.y,
            SRCCOPY | CAPTUREBLT,
        )?;
        SelectObject(memory, old);
        let header = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        };
        let mut info = BITMAPINFO {
            bmiHeader: header,
            ..Default::default()
        };
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        GetDIBits(
            memory,
            bitmap,
            0,
            h as u32,
            Some(pixels.as_mut_ptr().cast::<c_void>()),
            &mut info,
            DIB_RGB_COLORS,
        );
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        Ok(pixels)
    }
}

pub fn path_of(module: windows::Win32::Foundation::HMODULE) -> String {
    let mut path = [0u16; 1024];
    // SAFETY: `path` is valid for writes.
    let n = unsafe { GetModuleFileNameW(Some(module), &mut path) } as usize;
    String::from_utf16_lossy(&path[..n])
}

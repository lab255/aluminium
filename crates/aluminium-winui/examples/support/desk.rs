//! The desktop as a user and another process have it: input, captures,
//! windows, UI Automation, memory. For the probes only.
#![allow(dead_code)]

use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::{Duration, Instant};

use windows::core::{Interface, BOOL, HSTRING};
use windows::Win32::Foundation::{CloseHandle, HGLOBAL, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BitBlt, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject,
    GetDC, GetDIBits, GetPixel, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, CAPTUREBLT,
    DIB_RGB_COLORS, SRCCOPY,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ,
};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

type Outcome = Result<(), Box<dyn std::error::Error>>;

// --- input ------------------------------------------------------------------

fn send(inputs: &[INPUT]) {
    // SAFETY: whole INPUT structures.
    let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
    assert_eq!(sent as usize, inputs.len(), "not all input was sent");
}

/// The window that the keys are for.
static KEYS_TO: AtomicIsize = AtomicIsize::new(0);

/// From now on keys are for `hwnd`, and what it has over it: a dialog, a menu.
pub fn keys_to(hwnd: HWND) {
    KEYS_TO.store(hwnd.0 as isize, Ordering::SeqCst);
}

/// Keys go to the window in front, whose ever it is: then a check that nothing
/// happens would pass. So it has to be the one they are for.
fn assert_in_front() {
    let to = HWND(KEYS_TO.load(Ordering::SeqCst) as *mut c_void);
    assert!(!to.is_invalid(), "no window said that the keys are for it");
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        // SAFETY: plain queries.
        let (front, owner) = unsafe {
            let front = GetForegroundWindow();
            (front, GetAncestor(front, GA_ROOTOWNER))
        };
        if front == to || owner == to {
            return;
        }
        assert!(
            Instant::now() < end,
            "no key is sent: the window in front is not the one it is for, but {}",
            describe(front)
        );
        std::thread::sleep(Duration::from_millis(10));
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
    assert_in_front();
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

/// The key goes down, or up, and no more.
pub fn key_half(key: VIRTUAL_KEY, up: bool) {
    if !up {
        assert_in_front();
    }
    // SAFETY: a plain query.
    let place = unsafe { MapVirtualKeyW(key.0.into(), MAPVK_VK_TO_VSC) } as u16;
    let flags = if up { KEYEVENTF_KEYUP.0 } else { 0 };
    send(&[key_input(key, place, KEYBD_EVENT_FLAGS(flags))]);
}

/// Type `text` as characters.
pub fn type_text(text: &str) {
    text.encode_utf16().for_each(type_unit);
}

/// Type one unit: of an emoji that is one half.
pub fn type_unit(unit: u16) {
    assert_in_front();
    let none = VIRTUAL_KEY(0);
    send(&[
        key_input(none, unit, KEYEVENTF_UNICODE),
        key_input(none, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP),
    ]);
    std::thread::sleep(Duration::from_millis(15));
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

/// Move with the button as it is, by an event with the place in it. A drag
/// in XAML does not follow `SetCursorPos`.
pub fn move_to(at: POINT) {
    // SAFETY: plain queries.
    let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    let part = |v: i32, of: i32| (v * 65536 + 32768) / of;
    let mut input = button(MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE);
    input.Anonymous.mi.dx = part(at.x, w);
    input.Anonymous.mi.dy = part(at.y, h);
    send(&[input]);
}

/// The left button down, where the pointer is.
pub fn press_here() {
    send(&[button(MOUSEEVENTF_LEFTDOWN)]);
    std::thread::sleep(Duration::from_millis(40));
}

/// A move of one pixel, and another one back.
pub fn nudge() {
    let mut at = POINT::default();
    // SAFETY: a plain query.
    unsafe { GetCursorPos(&mut at) }.unwrap();
    for by in [1, 0] {
        move_to(POINT {
            x: at.x + by,
            y: at.y,
        });
        std::thread::sleep(Duration::from_millis(30));
    }
}

pub fn release() {
    send(&[button(MOUSEEVENTF_LEFTUP)]);
}

/// A click with the right button at `at`.
pub fn right_click(at: POINT) {
    move_to(at);
    right(true);
    right(false);
}

/// The right button, down or up, where the pointer is.
pub fn right(down: bool) {
    let flags = match down {
        true => MOUSEEVENTF_RIGHTDOWN,
        false => MOUSEEVENTF_RIGHTUP,
    };
    send(&[button(flags)]);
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
    turn(at, MOUSEEVENTF_WHEEL, -notches);
}

/// The wheel that goes sideways, in notches to the right.
pub fn wheel_across(at: POINT, notches: i32) {
    turn(at, MOUSEEVENTF_HWHEEL, notches);
}

fn turn(at: POINT, wheel: MOUSE_EVENT_FLAGS, notches: i32) {
    // SAFETY: pointer input on a test machine.
    unsafe {
        let _ = SetCursorPos(at.x, at.y);
    }
    send(&[INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: wheel,
                mouseData: (120 * notches) as u32,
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

pub fn describe(hwnd: HWND) -> String {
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

/// Tell every window that a setting has changed.
pub fn settings_changed() {
    // SAFETY: a message with no pointer of ours in it.
    unsafe {
        let (w, l) = (WPARAM(0), LPARAM(0));
        let (how, time) = (SMTO_ABORTIFHUNG, 1000);
        SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, w, l, how, time, None);
    }
}

/// Turn the system's high contrast on or off, and say what it is then.
pub fn high_contrast(on: bool) -> windows::core::Result<String> {
    let mut scheme = [0u16; 260];
    let mut value = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        lpszDefaultScheme: windows::core::PWSTR(scheme.as_mut_ptr()),
        ..Default::default()
    };
    // SAFETY: the action's own type, whose text has the room Windows asks for.
    unsafe {
        let to = (&mut value as *mut HIGHCONTRASTW).cast::<c_void>();
        let no = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
        SystemParametersInfoW(SPI_GETHIGHCONTRAST, value.cbSize, Some(to), no)?;
        if on {
            value.dwFlags |= HCF_HIGHCONTRASTON;
        } else {
            value.dwFlags &= !HCF_HIGHCONTRASTON;
        }
        SystemParametersInfoW(SPI_SETHIGHCONTRAST, value.cbSize, Some(to), SPIF_SENDCHANGE)?;
        SystemParametersInfoW(SPI_GETHIGHCONTRAST, value.cbSize, Some(to), no)?;
        let is_on = value.dwFlags.contains(HCF_HIGHCONTRASTON);
        Ok(format!(
            "on: {is_on}, {}",
            value.lpszDefaultScheme.to_string()?
        ))
    }
}

/// The colour the screen shows at `at`, as `#rrggbb`.
pub fn pixel(at: POINT) -> String {
    // SAFETY: a read of the screen; the context is given back.
    unsafe {
        let screen = GetDC(None);
        let c = GetPixel(screen, at.x, at.y).0;
        ReleaseDC(None, screen);
        format!("#{:02x}{:02x}{:02x}", c & 255, c >> 8 & 255, c >> 16 & 255)
    }
}

// --- the clipboard ----------------------------------------------------------

/// Another program may have it for a moment, one that looks at each text that is
/// copied say.
fn open_clipboard() -> windows::core::Result<()> {
    let end = Instant::now() + Duration::from_secs(2);
    loop {
        // SAFETY: a plain call; who opened it closes it.
        match unsafe { OpenClipboard(None) } {
            Err(_) if Instant::now() < end => std::thread::sleep(Duration::from_millis(20)),
            done => return done,
        }
    }
}

pub fn clipboard() -> String {
    // SAFETY: the clipboard's memory is read while it is open.
    unsafe {
        if open_clipboard().is_err() {
            return "(busy)".into();
        }
        let text = GetClipboardData(13)
            .map(|data| {
                let global = HGLOBAL(data.0);
                let text = GlobalLock(global).cast::<u16>();
                let text = windows::core::PCWSTR(text).to_string().unwrap_or_default();
                let _ = GlobalUnlock(global);
                text
            })
            .unwrap_or_else(|_| "(none)".into());
        let _ = CloseClipboard();
        text
    }
}

/// Nobody else can open the clipboard for `time`, from now on.
pub fn hold_clipboard(time: Duration) -> std::thread::JoinHandle<()> {
    let (has, had) = std::sync::mpsc::channel();
    let held = std::thread::spawn(move || {
        // SAFETY: opened and closed on this thread.
        unsafe {
            let open = OpenClipboard(None).is_ok();
            let _ = has.send(());
            std::thread::sleep(time);
            if open {
                let _ = CloseClipboard();
            }
        }
    });
    let _ = had.recv();
    held
}

pub fn set_clipboard(text: &str) -> Outcome {
    let wide = HSTRING::from(text);
    // SAFETY: the memory is as long as the text with its end, and is the
    // clipboard's after the call.
    unsafe {
        open_clipboard()?;
        EmptyClipboard()?;
        let global = GlobalAlloc(GMEM_MOVEABLE, (wide.len() + 1) * 2)?;
        let to = GlobalLock(global).cast::<u16>();
        std::ptr::copy_nonoverlapping(wide.as_ptr(), to, wide.len());
        *to.add(wide.len()) = 0;
        let _ = GlobalUnlock(global);
        SetClipboardData(13, Some(windows::Win32::Foundation::HANDLE(global.0)))?;
        CloseClipboard()?;
    }
    Ok(())
}

// --- UI Automation -------------------------------------------------------------

pub fn automation() -> windows::core::Result<IUIAutomation> {
    // SAFETY: a COM client on this thread.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
    }
}

pub fn line_of(element: &IUIAutomationElement) -> String {
    // SAFETY: plain reads of a live element.
    unsafe {
        let text =
            |b: windows::core::Result<windows::core::BSTR>| b.unwrap_or_default().to_string();
        let r = element.CurrentBoundingRectangle().unwrap_or_default();
        format!(
            "{} name={:?} id={:?} class={:?} framework={:?} rect=({},{})-({},{}){}{}",
            text(element.CurrentLocalizedControlType()),
            text(element.CurrentName()),
            text(element.CurrentAutomationId()),
            text(element.CurrentClassName()),
            text(element.CurrentFrameworkId()),
            r.left,
            r.top,
            r.right,
            r.bottom,
            if element
                .CurrentIsKeyboardFocusable()
                .is_ok_and(|b| b.as_bool())
            {
                " focusable"
            } else {
                ""
            },
            if element.CurrentHasKeyboardFocus().is_ok_and(|b| b.as_bool()) {
                " FOCUSED"
            } else {
                ""
            },
        )
    }
}

/// Print the tree under `hwnd`; then `invoke <automation id>`, if asked.
pub fn print_tree(hwnd: HWND, then: &[String]) -> Outcome {
    let automation = automation()?;
    // SAFETY: a UI Automation client reading another process.
    unsafe {
        let root = automation.ElementFromHandle(hwnd)?;
        let walker = automation.ControlViewWalker()?;
        let mut stack = vec![(root.clone(), 0)];
        let mut lines = 0;
        while let Some((element, depth)) = stack.pop() {
            println!("UIA {}{}", "  ".repeat(depth), line_of(&element));
            lines += 1;
            if lines > 200 {
                break;
            }
            let mut children = Vec::new();
            let mut next = walker.GetFirstChildElement(&element);
            while let Ok(child) = next {
                children.push((child.clone(), depth + 1));
                next = walker.GetNextSiblingElement(&child);
            }
            stack.extend(children.into_iter().rev());
        }
        if let [action, id] = then {
            let element = find(&automation, &root, id)?;
            if action == "invoke" {
                element
                    .GetCurrentPattern(UIA_InvokePatternId)?
                    .cast::<IUIAutomationInvokePattern>()?
                    .Invoke()?;
            }
            println!("UIA did {action} on {id}");
        }
    }
    Ok(())
}

/// The elements under `hwnd` as another program reads them: type, name, and
/// the place in the set. Not from the thread of the window.
pub fn read_tree(hwnd: isize) -> windows::core::Result<Vec<(String, String, i32, i32)>> {
    let automation = automation()?;
    let mut all = Vec::new();
    // SAFETY: a UI Automation client; the window outlives the call.
    unsafe {
        let root = automation.ElementFromHandle(HWND(hwnd as *mut c_void))?;
        let found = root.FindAll(TreeScope_Descendants, &automation.ControlViewCondition()?)?;
        for i in 0..found.Length()? {
            let element = found.GetElement(i)?;
            let placed: IUIAutomationElement4 = element.cast()?;
            all.push((
                element.CurrentLocalizedControlType()?.to_string(),
                element.CurrentName()?.to_string(),
                placed.CurrentPositionInSet()?,
                placed.CurrentSizeOfSet()?,
            ));
        }
    }
    Ok(all)
}

/// The name and the kind of what UI Automation finds at a point.
pub fn at_point(x: i32, y: i32) -> windows::core::Result<String> {
    // SAFETY: a UI Automation client.
    unsafe {
        let found = automation()?.ElementFromPoint(POINT { x, y })?;
        Ok(format!(
            "{} {:?}",
            found.CurrentLocalizedControlType()?,
            found.CurrentName()?.to_string()
        ))
    }
}

/// Set the only slider under `hwnd` as another program does: what the call
/// gave, and the value, least and most the program reads then. Not from the
/// thread of the window.
pub fn set_range(hwnd: isize, to: f64) -> windows::core::Result<(Result<(), String>, [f64; 3])> {
    let automation = automation()?;
    // SAFETY: a UI Automation client; the window outlives the call.
    unsafe {
        let root = automation.ElementFromHandle(HWND(hwnd as *mut c_void))?;
        let kind = windows::Win32::System::Variant::VARIANT::from(UIA_SliderControlTypeId.0);
        let is = automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &kind)?;
        let range: IUIAutomationRangeValuePattern = root
            .FindFirst(TreeScope_Descendants, &is)?
            .GetCurrentPattern(UIA_RangeValuePatternId)?
            .cast()?;
        let set = range.SetValue(to).map_err(|error| error.to_string());
        std::thread::sleep(Duration::from_millis(100));
        let read = [
            range.CurrentValue()?,
            range.CurrentMinimum()?,
            range.CurrentMaximum()?,
        ];
        Ok((set, read))
    }
}

pub fn find(
    automation: &IUIAutomation,
    root: &IUIAutomationElement,
    id: &str,
) -> windows::core::Result<IUIAutomationElement> {
    // SAFETY: a UI Automation client reading another process.
    unsafe {
        let value = windows::Win32::System::Variant::VARIANT::from(id);
        let condition = automation.CreatePropertyCondition(UIA_AutomationIdPropertyId, &value)?;
        root.FindFirst(TreeScope_Descendants, &condition)
    }
}

/// Read the tree under `hwnd` both ways; then what is at a point; then focus
/// and invoke the element `args[0]`.
pub fn walk(hwnd: HWND, args: &[String]) -> Outcome {
    let automation = automation()?;
    // SAFETY: a UI Automation client reading another process.
    unsafe {
        let root = automation.ElementFromHandle(hwnd)?;
        let walker = automation.ControlViewWalker()?;
        for forwards in [true, false] {
            println!("WALK {}", if forwards { "forwards" } else { "backwards" });
            let mut stack = vec![(root.clone(), 0)];
            while let Some((element, depth)) = stack.pop() {
                println!("WALK {}{}", "  ".repeat(depth), line_of(&element));
                let mut children = Vec::new();
                let mut next = if forwards {
                    walker.GetFirstChildElement(&element)
                } else {
                    walker.GetLastChildElement(&element)
                };
                while let Ok(child) = next {
                    children.push((child.clone(), depth + 1));
                    next = if forwards {
                        walker.GetNextSiblingElement(&child)
                    } else {
                        walker.GetPreviousSiblingElement(&child)
                    };
                }
                stack.extend(children.into_iter().rev());
            }
        }
        let at = POINT {
            x: args[1].parse()?,
            y: args[2].parse()?,
        };
        println!(
            "WALK at the point: {}",
            line_of(&automation.ElementFromPoint(at)?)
        );
        let ours = find(&automation, &root, &args[0])?;
        println!("WALK SetFocus: {:?}", ours.SetFocus());
        std::thread::sleep(Duration::from_millis(200));
        println!(
            "WALK focused: {}",
            line_of(&automation.GetFocusedElement()?)
        );
        let row = match args.get(3) {
            Some(id) => find(&automation, &root, id)?,
            None => ours,
        };
        println!("WALK invoke: {}", line_of(&row));
        let invoke = row
            .GetCurrentPattern(UIA_InvokePatternId)
            .and_then(|p| p.cast::<IUIAutomationInvokePattern>())
            .and_then(|p| p.Invoke());
        println!("WALK Invoke: {invoke:?}");
    }
    Ok(())
}

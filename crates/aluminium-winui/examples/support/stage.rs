//! A window and a message loop of ours with an island in it, for the probes.
#![allow(dead_code)]

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use aluminium_winui::bindings::*;
use aluminium_winui::xaml::activation::RuntimeFolder;
use aluminium_winui::xaml::host::{pre_translate, Island, Runtime};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::Interface;

pub type Outcome = Result<(), Box<dyn std::error::Error>>;

pub fn result(name: &str, value: impl std::fmt::Display) {
    println!("RESULT {name}: {value}");
}

/// The start of a process: its scaling, its apartment, and the runtime's
/// folder when that is not the program's.
pub fn start_process(folder: Option<&Path>) -> windows::core::Result<Option<RuntimeFolder>> {
    // SAFETY: start-up of a process of our own.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }
    let folder = folder.map(RuntimeFolder::activate).transpose()?;
    RESOURCES.with(|r| {
        *r.borrow_mut() = std::env::var_os("PROBE_PRI")
            .map(PathBuf::from)
            .or_else(|| folder.as_ref().map(RuntimeFolder::resources));
    });
    Ok(folder)
}

// --- a window and a loop of ours ---------------------------------------

unsafe extern "system" fn procedure(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_APP + 1 {
        WORK.with(|work| {
            if let Some(work) = &*work.borrow() {
                work();
            }
        });
        return LRESULT(0);
    }
    if m == WM_ACTIVATE {
        // As the backend's shell: the child that had the keyboard has it back.
        // SAFETY: plain queries, and a window of this thread.
        unsafe {
            if w.0 & 0xffff == WA_INACTIVE as usize {
                LEFT.with(|left| left.borrow_mut().insert(h.0 as usize, GetFocus()));
            } else if let Some(left) = LEFT.with(|left| left.borrow_mut().remove(&(h.0 as usize))) {
                if IsChild(h, left).as_bool() {
                    let _ = SetFocus(Some(left));
                    return LRESULT(0);
                }
            }
        }
    }
    // SAFETY: the arguments Windows passed.
    unsafe { DefWindowProcW(h, m, w, l) }
}

thread_local! {
    /// Who had the keyboard in each window that was left.
    static LEFT: RefCell<std::collections::HashMap<usize, HWND>> = RefCell::default();
}

pub type Work = RefCell<Option<Box<dyn Fn()>>>;
thread_local! {
    /// What `WM_APP + 1` does.
    pub static WORK: Work = const { RefCell::new(None) };
}

thread_local! {
    /// The file with XAML's styles, when it is not beside the program.
    static RESOURCES: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

pub fn start_runtime() -> windows_core::Result<Rc<Runtime>> {
    RESOURCES.with(|r| Runtime::of_thread(r.borrow().as_deref()))
}

pub fn window(title: &str) -> windows::core::Result<HWND> {
    // SAFETY: plain window creation; the class name is static.
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = w!("AluminiumWinUiProbe");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: windows::Win32::Graphics::Gdi::HBRUSH(6 as _),
            ..Default::default()
        });
        CreateWindowExW(
            WS_EX_TOPMOST,
            class,
            &HSTRING::from(title),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            40,
            40,
            640,
            480,
            None,
            None,
            Some(instance.into()),
            None,
        )
    }
}

pub fn child(parent: HWND, class: PCWSTR, text: &str, r: RECT) -> windows::core::Result<HWND> {
    let style = WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WS_TABSTOP | WS_BORDER;
    // SAFETY: a stock control in a window of this thread.
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            &HSTRING::from(text),
            style,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            Some(parent),
            None,
            None,
            None,
        )
    }
}

pub fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

pub fn deliver(message: &MSG) {
    if !pre_translate(message) {
        // SAFETY: a message from this thread's queue.
        unsafe {
            let _ = TranslateMessage(message);
            DispatchMessageW(message);
        }
    }
}

/// Deliver what is queued, and return: how many messages.
pub fn pump() -> usize {
    let mut message = MSG::default();
    let mut count = 0;
    // SAFETY: `message` is valid for writes.
    while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
        deliver(&message);
        count += 1;
        if count > 100_000 {
            break; // never idle
        }
    }
    count
}

pub fn pump_for(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        pump();
        std::thread::sleep(Duration::from_millis(2));
    }
}

pub fn pump_until(ms: u64, done: impl Fn() -> bool) -> bool {
    let end = Instant::now() + Duration::from_millis(ms);
    while !done() {
        if Instant::now() > end {
            return false;
        }
        pump();
        std::thread::sleep(Duration::from_millis(1));
    }
    true
}

pub struct Stage {
    // In the order they end.
    pub island: Island,
    pub canvas: Canvas,
    pub hwnd: HWND,
    pub runtime: Rc<Runtime>,
}

impl Drop for Stage {
    fn drop(&mut self) {
        WORK.with(|w| w.borrow_mut().take());
    }
}

pub fn stage(area: RECT) -> Result<Stage, Box<dyn std::error::Error>> {
    let runtime = start_runtime()?;
    let hwnd = window("Probe")?;
    let island = Island::new(hwnd)?;
    let canvas = Canvas::new()?;
    island.set_content(&canvas.cast()?)?;
    island.place(area)?;
    Ok(Stage {
        island,
        canvas,
        hwnd,
        runtime,
    })
}

impl Stage {
    pub fn add<T: Interface>(&self, element: &T, name: &str, r: RECT) -> windows_core::Result<()> {
        let ui: UIElement = element.cast()?;
        let sized: FrameworkElement = element.cast()?;
        sized.SetName(name)?;
        sized.SetWidth(f64::from(r.right - r.left))?;
        sized.SetHeight(f64::from(r.bottom - r.top))?;
        Canvas::SetLeft(&ui, f64::from(r.left))?;
        Canvas::SetTop(&ui, f64::from(r.top))?;
        let object: DependencyObject = element.cast()?;
        AutomationProperties::SetAutomationId(&object, name)?;
        self.canvas.cast::<IPanel>()?.Children()?.Append(&ui)
    }

    pub fn show(&self) {
        super::desk::keys_to(self.hwnd);
        // SAFETY: our window.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOW);
            let _ = SetForegroundWindow(self.hwnd);
        }
        // A press is lost whose pointer was on the title bar before, if this
        // thread, which also sends it, had no turn in between.
        super::desk::move_to(super::desk::to_screen(self.hwnd, 4, 4));
        pump_for(400);
    }
}

pub fn button(text: &str) -> windows_core::Result<Button> {
    let button = Button::new()?;
    button.cast::<IContentControl>()?.SetContent(&boxed(text))?;
    Ok(button)
}

pub fn boxed(text: &str) -> windows_core::IInspectable {
    windows_reference::IReference::from(text).into()
}

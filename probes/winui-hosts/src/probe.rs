//! What is tried, in the order it is tried, and what is looked at after it.

use std::cell::Cell;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use windows::core::{Interface as _, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HMODULE};
use windows::Win32::System::ApplicationInstallationAndServicing::{
    ActivateActCtx, CreateActCtxW, DeactivateActCtx, GetCurrentActCtx, ReleaseActCtx, ACTCTXW,
};
use windows::Win32::System::Com::{
    CoIncrementMTAUsage, CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Diagnostics::Debug::{
    AddVectoredExceptionHandler, RemoveVectoredExceptionHandler, RtlCaptureStackBackTrace,
    EXCEPTION_POINTERS,
};
use windows::Win32::System::LibraryLoader::{
    GetDllDirectoryW, GetModuleHandleExW, LoadLibraryExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
    GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, LOAD_WITH_ALTERED_SEARCH_PATH,
};
use windows::Win32::System::ProcessStatus::EnumProcessModules;
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::System::WinRT::RoGetActivationFactory;
use windows::Win32::UI::HiDpi::{
    GetThreadDpiAwarenessContext, SetThreadDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_A;
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyWindow, GetForegroundWindow, SetForegroundWindow, ShowWindow, SW_SHOW,
};
use windows_core::Interface;

use crate::bindings::*;
use crate::desk;
use crate::handler;
use crate::host::Runtime;
use crate::stage::*;

const BASE: &str = "MICROSOFT_WINDOWSAPPRUNTIME_BASE_DIRECTORY";

/// One session; 0 when it showed, typed, opened and ended, and the process is
/// as it was.
pub fn run(runtime: &str, route: &str, n: u32) -> i32 {
    let runtime = PathBuf::from(runtime);
    // SAFETY: the function only reads and prints.
    let watch = unsafe { AddVectoredExceptionHandler(1, Some(crashed)) };
    let before = Process::now();
    let mut failed = 0;
    {
        result("session", format!("{n} begins, route {route}"));
        let done = std::panic::catch_unwind(|| session(&runtime, route, n));
        match done {
            Ok(Ok(())) => result("session", format!("{n} ended")),
            Ok(Err(error)) => {
                result("session", format!("{n} FAILED: {error}"));
                failed += 1;
            }
            Err(_) => {
                result("session", format!("{n} FAILED: a panic"));
                failed += 1;
            }
        }
        let after = Process::now();
        result("process as before", after == before);
        if after != before {
            result("before", format!("{before:?}"));
            result("after", format!("{after:?}"));
            failed += 1;
        }
    }
    if failed == 0 && !modules(&runtime) {
        failed += 1;
    }
    // SAFETY: the handle of above.
    unsafe { RemoveVectoredExceptionHandler(watch) };
    failed
}

/// Says where an access violation is, for the log.
unsafe extern "system" fn crashed(info: *mut EXCEPTION_POINTERS) -> i32 {
    // SAFETY: what Windows passes, for the length of this call.
    let record = unsafe { &*(*info).ExceptionRecord };
    if record.ExceptionCode.0 as u32 == 0xc000_0005 {
        let address = record.ExceptionInformation[1];
        println!(
            "RESULT CRASH: {} {} {address:#x} ({})",
            place(record.ExceptionAddress as usize),
            if record.ExceptionInformation[0] == 0 {
                "reads"
            } else {
                "writes or runs"
            },
            place(address),
        );
        let mut frames = [std::ptr::null_mut(); 40];
        // SAFETY: the buffer says its size.
        let n = unsafe { RtlCaptureStackBackTrace(0, &mut frames, None) } as usize;
        for frame in &frames[..n] {
            println!("RESULT CRASH:   {}", place(*frame as usize));
        }
        let names = std::backtrace::Backtrace::force_capture().to_string();
        for line in names
            .lines()
            .filter(|l| l.contains("winui_hosts") || l.contains("src"))
        {
            println!("RESULT CRASH, ours: {}", line.trim());
        }
    }
    0 // go on searching
}

/// A module and an offset in it.
fn place(address: usize) -> String {
    let mut module = HMODULE::default();
    let flags =
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    // SAFETY: with these flags the "name" is an address, and no text.
    match unsafe { GetModuleHandleExW(flags, PCWSTR(address as *const u16), &mut module) } {
        Ok(()) => {
            let path = desk::path_of(module);
            let name = path.rsplit('\\').next().unwrap_or_default().to_string();
            format!("{name}+{:#x}", address - module.0 as usize)
        }
        Err(_) => "no module".into(),
    }
}

/// What of the process a library can change under its host, as far as Windows
/// tells. The one thing it does not tell is the search order set with
/// `SetDefaultDllDirectories`, which nothing here calls.
#[derive(Debug, PartialEq)]
struct Process {
    dll_directory: String,
    current_directory: Option<PathBuf>,
    path: Option<std::ffi::OsString>,
    base: Option<std::ffi::OsString>,
    context: isize,
    scaling: isize,
}

impl Process {
    fn now() -> Self {
        let mut folder = [0u16; 1024];
        let mut context = HANDLE::default();
        // SAFETY: plain queries; the context's count goes down again.
        unsafe {
            let n = GetDllDirectoryW(Some(&mut folder)) as usize;
            if GetCurrentActCtx(&mut context).is_ok() && !context.is_invalid() {
                ReleaseActCtx(context);
            }
            Self {
                dll_directory: String::from_utf16_lossy(&folder[..n]),
                current_directory: std::env::current_dir().ok(),
                path: std::env::var_os("PATH"),
                base: std::env::var_os(BASE),
                context: context.0 as isize,
                scaling: GetThreadDpiAwarenessContext().0 as isize,
            }
        }
    }
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

/// An activation context from a manifest file, active on this thread, and so
/// on the threads this one starts, until it is dropped.
struct Context(HANDLE, usize);

impl Context {
    fn of(manifest: &Path) -> Result<Self, String> {
        let file = wide(manifest);
        let context = ACTCTXW {
            cbSize: size_of::<ACTCTXW>() as u32,
            lpSource: PCWSTR(file.as_ptr()),
            ..Default::default()
        };
        let mut cookie = 0;
        // SAFETY: the string outlives the call.
        unsafe {
            let handle = CreateActCtxW(&context).map_err(|e| format!("CreateActCtxW: {e}"))?;
            ActivateActCtx(Some(handle), &mut cookie)
                .map_err(|e| format!("ActivateActCtx: {e}"))?;
            Ok(Self(handle, cookie))
        }
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: activated on this thread (a handle is not `Send`).
        unsafe {
            let done = DeactivateActCtx(0, self.1);
            result("context left", format!("{done:?}"));
            ReleaseActCtx(self.0);
        }
    }
}

/// The thread's apartment and scaling, given back at the end.
struct Thread(bool, bool, windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT);

impl Thread {
    fn begin(stay: bool) -> Self {
        // SAFETY: both are undone in `drop`.
        unsafe {
            let apartment = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            result("apartment", format!("{:?}", apartment));
            let before = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            Self(apartment.is_ok(), stay, before)
        }
    }
}

impl Drop for Thread {
    fn drop(&mut self) {
        // SAFETY: what `begin` did.
        unsafe {
            SetThreadDpiAwarenessContext(self.2);
            if self.0 && !self.1 {
                CoUninitialize();
            }
        }
    }
}

/// The environment variable, for the route that uses it.
struct Base;

impl Drop for Base {
    fn drop(&mut self) {
        std::env::remove_var(BASE);
    }
}

/// The way to the DLLs, for one session or for the end.
///
/// - `none`: nothing. It has to fail, or the others show nothing.
/// - `context`: the program's manifest as #171 makes it.
/// - `loadfrom`: with the files' places in it.
/// - `assembly`: it names an assembly in the runtime's folder, and that one
///   has the files.
/// - `preload`: as `context`, and each DLL is loaded by its full path before
///   anything asks for it.
fn way(runtime: &Path, route: &str) -> Result<Option<Context>, String> {
    let manifest = match route.split('-').next().unwrap_or_default() {
        "none" => return Ok(None),
        "context" | "preload" => "runtime.manifest",
        "loadfrom" => "runtime-loadfrom.manifest",
        "assembly" => "program.manifest",
        other => return Err(format!("no route {other}")),
    };
    let context = Context::of(&runtime.join(manifest))?;
    if route.starts_with("preload") {
        preload(runtime);
    }
    Ok(Some(context))
}

/// What a route has after its way:
///
/// - `stay`: the thread's apartment stays between sessions.
/// - `mta`: COM stays in the process, though not on the thread.
/// - `keep`: WinUI and the thread's queue stay too, until [`end`].
/// - `plain`: nobody says where `resources.pri` is.
/// - `variable`: Microsoft's own variable says it, not XAML's event.
fn session(runtime: &Path, route: &str, n: u32) -> Result<(), String> {
    let has = |option| route.split('-').skip(1).any(|o| o == option);
    if has("mta") {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            // SAFETY: no conditions. Never given back: that is the point.
            let kept = unsafe { CoIncrementMTAUsage() };
            result("COM kept", format!("{:?}", kept.map(|_| ())));
        });
    }
    let _thread = Thread::begin(has("stay") || has("keep"));
    let _way = way(runtime, route)?;
    let _base = has("variable").then(|| {
        let mut folder = runtime.as_os_str().to_owned();
        folder.push("\\");
        std::env::set_var(BASE, folder);
        Base
    });
    let told = !has("plain") && !has("variable");
    use_resources(told.then(|| runtime.join("resources.pri")));
    let shown = if classes() {
        show(n).map_err(|e| e.to_string())
    } else {
        Err("Windows does not find the classes".into())
    };
    if has("keep") {
        return shown;
    }
    // The queue ends before the context and the apartment do.
    let ended = Runtime::end();
    result("WinUI's end", format!("{ended:?}"));
    shown.and(ended.map_err(|e| e.to_string()))
}

/// For `keep`: the end of WinUI, when the host is about to leave.
pub fn end(runtime: &str, route: &str) -> i32 {
    let way = way(Path::new(runtime), route);
    let ended = Runtime::end();
    result("WinUI's end, last", format!("{ended:?}"));
    i32::from(way.is_err() || ended.is_err())
}

/// Whether Windows itself finds the classes: the bindings would also look for
/// a DLL that is named after the class.
fn classes() -> bool {
    let mut all = true;
    for class in [
        "Microsoft.UI.Dispatching.DispatcherQueueController",
        "Microsoft.UI.Xaml.Application",
        "Microsoft.UI.Xaml.Controls.XamlControlsResources",
        "Microsoft.Windows.ApplicationModel.Resources.ResourceManager",
    ] {
        // SAFETY: an activation by name; the object is dropped.
        let found =
            unsafe { RoGetActivationFactory::<windows::core::IInspectable>(&HSTRING::from(class)) };
        let text = match &found {
            Ok(factory) => format!("found {}", !factory.as_raw().is_null()),
            Err(error) => format!("{error:?}"),
        };
        all &= found.is_ok();
        result(class, text);
    }
    all
}

fn preload(runtime: &Path) {
    let began = std::time::Instant::now();
    let files = std::fs::read_dir(runtime).into_iter().flatten().flatten();
    for file in files.map(|f| f.path()) {
        if file
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("dll"))
        {
            let name = wide(&file);
            // SAFETY: a DLL of the runtime's by its full path.
            let done = unsafe {
                LoadLibraryExW(PCWSTR(name.as_ptr()), None, LOAD_WITH_ALTERED_SEARCH_PATH)
            };
            if let Err(error) = done {
                result("preload", format!("{}: {error}", file.display()));
            }
        }
    }
    result("preload", format!("{:?}", began.elapsed()));
}

fn show(n: u32) -> Outcome {
    let began = std::time::Instant::now();
    let stage = stage(rect(0, 0, 600, 420))?;
    let field = TextBox::new()?;
    stage.add(&field, "field", rect(20, 20, 200, 32))?;
    let combo = ComboBox::new()?;
    let items = combo.cast::<IItemsControl>()?.Items()?;
    for i in 0..6 {
        items.Append(&boxed(&format!("Choice {i}")))?;
    }
    stage.add(&combo, "combo", rect(20, 80, 200, 32))?;
    let opener = button("Menu")?;
    stage.add(&opener, "opener", rect(320, 20, 160, 32))?;
    let menu = MenuFlyout::new()?;
    for i in 0..5 {
        let item = MenuFlyoutItem::new()?;
        item.SetText(&format!("Item {i}"))?;
        menu.Items()?.Append(&item.cast::<MenuFlyoutItemBase>()?)?;
    }
    let loaded = Rc::new(Cell::new(false));
    let seen = loaded.clone();
    let element: IFrameworkElement = field.cast()?;
    let _loaded = element.Loaded(handler!(move || seen.set(true)))?;
    // SAFETY: our window.
    unsafe {
        let _ = ShowWindow(stage.hwnd, SW_SHOW);
    }
    if !pump_until(15_000, || loaded.get()) {
        return Err("the content did not load in 15 seconds".into());
    }
    result("until it is loaded", format!("{:?}", began.elapsed()));
    // The key goes to the window in front, so ours has to be.
    let hwnd = stage.hwnd;
    let in_front = pump_until(10_000, || unsafe {
        // SAFETY: a request and a query.
        let _ = SetForegroundWindow(hwnd);
        GetForegroundWindow() == hwnd
    });
    result("in front", in_front);
    pump_for(300);
    result(
        "field focused",
        field.cast::<UIElement>()?.Focus(FocusState::Programmatic)?,
    );
    pump_for(300);
    desk::key_with(VK_A, None);
    let text = || field.Text().unwrap_or_default();
    pump_until(5_000, || !text().is_empty());
    result("typed", text());
    let typed = text() == "a";

    combo.cast::<IComboBox>()?.SetIsDropDownOpen(true)?;
    pump_for(900);
    let dropped = combo.cast::<IComboBox>()?.IsDropDownOpen()?;
    result("drop-down open", dropped);
    desk::print_windows("drop-down");
    desk::capture_screen(&format!("{}-{n}-dropdown.bmp", host()))?;
    combo.cast::<IComboBox>()?.SetIsDropDownOpen(false)?;
    pump_for(400);

    let flyout: IFlyoutBase = menu.cast()?;
    let inside = flyout.IsConstrainedToRootBounds();
    result("menu constrained to the island", format!("{inside:?}"));
    flyout.ShowAt(&opener.cast::<FrameworkElement>()?)?;
    pump_for(900);
    let opened = flyout.IsOpen()?;
    result("menu open", opened);
    desk::print_windows("menu");
    desk::capture_screen(&format!("{}-{n}-menu.bmp", host()))?;
    flyout.Hide()?;
    pump_for(400);
    result(
        "panic in a handler",
        format!("{:?}", crate::local::take_panic()),
    );
    result("private MB", desk::private_mb());

    drop(_loaded);
    drop((element, field, combo, opener, menu, flyout, items));
    drop(stage);
    // SAFETY: our window, after its island.
    unsafe { DestroyWindow(hwnd)? };
    if typed && dropped && opened {
        Ok(())
    } else {
        Err("shown, but not all of it worked".into())
    }
}

/// `node` or `bun`.
fn host() -> String {
    let program = std::env::current_exe().unwrap_or_default();
    program
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Every file of Microsoft's runtime that is loaded is the one of our folder.
fn modules(runtime: &Path) -> bool {
    let mut found = vec![HMODULE::default(); 2048];
    let mut size = 0;
    let bytes = (found.len() * size_of::<HMODULE>()) as u32;
    // SAFETY: the buffer has that many bytes.
    if unsafe { EnumProcessModules(GetCurrentProcess(), found.as_mut_ptr(), bytes, &mut size) }
        .is_err()
    {
        return false;
    }
    found.truncate(size as usize / size_of::<HMODULE>());
    let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    let folder = lower(runtime);
    let system = lower(Path::new(
        &std::env::var_os("SystemRoot").unwrap_or_default(),
    ));
    let (mut ours, mut others) = (0, 0);
    for module in found {
        let path = lower(Path::new(&desk::path_of(module)));
        if path.starts_with(&folder) {
            ours += 1;
            result("runtime's module", path.display());
        } else if path.starts_with(&system) {
            // An installed runtime of Windows' own is in there too.
            if path.to_string_lossy().contains("windowsappruntime") {
                others += 1;
                result("ANOTHER RUNTIME", path.display());
            }
        } else {
            let foreign = path.to_string_lossy().contains("windowsapps");
            others += usize::from(foreign);
            result(
                if foreign {
                    "ANOTHER RUNTIME"
                } else {
                    "the host's module"
                },
                path.display(),
            );
        }
    }
    result(
        "modules",
        format!("{ours} of the runtime's folder, {others} of another runtime"),
    );
    ours >= 5 && others == 0
}

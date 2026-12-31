//! An app that wants WinUI and takes today's Windows backend when WinUI does
//! not start: WinUI is tried first, on the thread that then has the app.
//! Prints what the attempt left on the thread and in the process.

#[path = "support/proof_app.rs"]
mod proof_app;

#[cfg(not(target_os = "windows"))]
fn main() -> Result<(), aluminium::AluError> {
    aluminium::AppExt::run(proof_app::app())
}

/// The core starts the app (`UiCore::init`), and with it these hooks, from
/// inside `run`: once, on the one backend that was chosen before.
#[cfg(target_os = "windows")]
fn app() -> aluminium::prelude::App {
    println!("LEFT the app is made and goes to a backend");
    proof_app::app().on_start(|_| println!("LEFT the start hooks run"))
}

#[cfg(target_os = "windows")]
fn main() -> Result<(), aluminium::AluError> {
    left::print("before");
    let begun = std::time::Instant::now();
    let done = match aluminium_winui::WinUiBackend::prepare() {
        Ok(backend) => {
            println!("LEFT WinUI started in {:?}", begun.elapsed());
            left::print("with WinUI");
            app().run_with(backend)
        }
        Err(error) => {
            println!("LEFT WinUI failed after {:?}: {error}", begun.elapsed());
            left::print("after the failure");
            aluminium::AppExt::run(app())
        }
    };
    left::print("at the end");
    done
}

#[cfg(target_os = "windows")]
mod left {
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::Media::Audio::CoRegisterMessageFilter;
    use windows::Win32::System::Com::{CoGetApartmentType, APTTYPE, APTTYPEQUALIFIER};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::HiDpi::{
        AreDpiAwarenessContextsEqual, GetThreadDpiAwarenessContext,
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, DPI_AWARENESS_CONTEXT_UNAWARE,
    };
    use windows::Win32::UI::WindowsAndMessaging::{EnumThreadWindows, GetClassNameW};

    unsafe extern "system" fn name(hwnd: HWND, to: LPARAM) -> BOOL {
        let mut class = [0; 128];
        // SAFETY: `to` is the vector `print` passed; the buffer is ours.
        unsafe {
            let length = GetClassNameW(hwnd, &mut class) as usize;
            let names = &mut *(to.0 as *mut Vec<String>);
            names.push(String::from_utf16_lossy(&class[..length]));
        }
        true.into()
    }

    pub fn print(when: &str) {
        // SAFETY: queries of this thread; the message filter is put back.
        unsafe {
            let scaling = GetThreadDpiAwarenessContext();
            let is = |other| AreDpiAwarenessContextsEqual(scaling, other).as_bool();
            let scaling = if is(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) {
                "per monitor, v2"
            } else if is(DPI_AWARENESS_CONTEXT_UNAWARE) {
                "unaware"
            } else {
                "other"
            };
            println!("LEFT {when}: scaling: {scaling}");

            let (mut kind, mut more) = (APTTYPE::default(), APTTYPEQUALIFIER::default());
            let apartment = CoGetApartmentType(&mut kind, &mut more);
            println!("LEFT {when}: apartment: {apartment:?} {kind:?} {more:?}");

            let mut filter = None;
            let read = CoRegisterMessageFilter(None, Some(&mut filter));
            println!(
                "LEFT {when}: message filter: {} ({read:?})",
                filter.is_some()
            );
            if filter.is_some() {
                let _ = CoRegisterMessageFilter(filter.as_ref(), None);
            }

            let mut windows = Vec::<String>::new();
            let to = LPARAM(&mut windows as *mut _ as isize);
            let _ = EnumThreadWindows(GetCurrentThreadId(), Some(name), to);
            println!("LEFT {when}: windows: {windows:?}");
        }
        // Without the class's DLL this answers false too.
        let queue = aluminium_winui::xaml::host::has_queue();
        println!("LEFT {when}: dispatcher queue: {queue}");
        let loaded: Vec<&str> = [
            "Microsoft.UI.Xaml.dll",
            "Microsoft.UI.Xaml.Controls.dll",
            "Microsoft.UI.dll",
            "Microsoft.UI.Input.dll",
            "Microsoft.UI.Windowing.Core.dll",
            "Microsoft.InputStateManager.dll",
            "CoreMessagingXP.dll",
            "dcompi.dll",
            "dwmcorei.dll",
            "Microsoft.WindowsAppRuntime.dll",
            "CoreMessaging.dll",
        ]
        .into_iter()
        // SAFETY: plain query.
        .filter(|m| unsafe { GetModuleHandleW(&windows::core::HSTRING::from(*m)) }.is_ok())
        .collect();
        println!("LEFT {when}: loaded: {loaded:?}");
    }
}

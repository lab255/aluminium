//! Common Controls version 6 ("visual styles") without an application
//! manifest.
//!
//! Windows loads the classic comctl32 5.x unless the code creating a
//! control runs under an activation context that asks for 6.0. Apps
//! usually get one from a manifest embedded at build time; this library
//! makes its own instead, so an app needs no build script:
//!
//! 1. Create an activation context from the comctl32 6.0 manifest that
//!    ships inside `shell32.dll` (resource 124). If that fails, write the
//!    same dependency to a manifest file in the temp directory and use it.
//! 2. Activate it on the UI thread for as long as the backend runs. Window
//!    classes such as `Button` and `Edit` are then redirected to their 6.0
//!    versions at `CreateWindowExW`.
//! 3. Load `comctl32.dll` under that context, which yields the 6.0 module,
//!    and resolve every comctl32 function the backend calls from it at run
//!    time.
//!
//! Step 3 matters: a static import would load comctl32 5.x at process
//! start, and the backend's `SetWindowSubclass` calls would then go to a
//! different subclassing implementation from the one 6.0 controls (the
//! up-down buddy, for one) use internally.
//!
//! An app that embeds its own manifest (see the crate README) gets 6.0
//! from it; activating a second 6.0 context on top is harmless.

use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::OnceLock;

use windows::core::{s, w, BOOL, HRESULT, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HMODULE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::ApplicationInstallationAndServicing::{
    ActivateActCtx, CreateActCtxW, DeactivateActCtx, GetCurrentActCtx, ReleaseActCtx, ACTCTXW,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::UI::Controls::{
    ICC_BAR_CLASSES, ICC_PROGRESS_CLASS, ICC_STANDARD_CLASSES, ICC_TAB_CLASSES, ICC_UPDOWN_CLASS,
    INITCOMMONCONTROLSEX,
};
use windows::Win32::UI::Shell::{DLLVERSIONINFO, SUBCLASSPROC};

/// `ACTCTX_FLAG_ASSEMBLY_DIRECTORY_VALID` (WinBase.h).
const ACTCTX_FLAG_ASSEMBLY_DIRECTORY_VALID: u32 = 0x4;
/// `ACTCTX_FLAG_RESOURCE_NAME_VALID` (WinBase.h).
const ACTCTX_FLAG_RESOURCE_NAME_VALID: u32 = 0x8;
/// The comctl32 6.0 manifest resource inside `shell32.dll`.
const SHELL32_COMCTL6_MANIFEST: usize = 124;

/// The fallback manifest: a dependency on Common Controls 6.0.
const COMCTL6_MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls"
        version="6.0.0.0" processorArchitecture="*"
        publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
</assembly>
"#;

type InitCommonControlsExFn = unsafe extern "system" fn(*const INITCOMMONCONTROLSEX) -> BOOL;
type SetWindowSubclassFn = unsafe extern "system" fn(HWND, SUBCLASSPROC, usize, usize) -> BOOL;
type RemoveWindowSubclassFn = unsafe extern "system" fn(HWND, SUBCLASSPROC, usize) -> BOOL;
type GetWindowSubclassFn = unsafe extern "system" fn(HWND, SUBCLASSPROC, usize, *mut usize) -> BOOL;
type DefSubclassProcFn = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;
type DllGetVersionFn = unsafe extern "system" fn(*mut DLLVERSIONINFO) -> HRESULT;
type TaskDialogIndirectFn = unsafe extern "system" fn(
    *const windows::Win32::UI::Controls::TASKDIALOGCONFIG,
    *mut i32,
    *mut i32,
    *mut BOOL,
) -> HRESULT;

/// The comctl32 functions the backend calls, resolved from the module that
/// loaded under the 6.0 activation context.
pub(super) struct Comctl32 {
    set_window_subclass: SetWindowSubclassFn,
    remove_window_subclass: RemoveWindowSubclassFn,
    get_window_subclass: GetWindowSubclassFn,
    def_subclass_proc: DefSubclassProcFn,
    dll_get_version: Option<DllGetVersionFn>,
    /// Only comctl32 6.0 exports it.
    task_dialog_indirect: Option<TaskDialogIndirectFn>,
}

static COMCTL32: OnceLock<Comctl32> = OnceLock::new();

/// The resolved comctl32 functions. Panics if called before
/// [`VisualStyles::activate`] has loaded the module, which every entry
/// point does before creating a window.
pub(super) fn comctl32() -> &'static Comctl32 {
    COMCTL32
        .get()
        .expect("comctl32 is loaded by VisualStyles::activate before any window exists")
}

impl Comctl32 {
    /// `SetWindowSubclass`.
    ///
    /// # Safety
    /// `hwnd` must be a live window on this thread; `proc_` must stay
    /// valid for as long as it is installed.
    pub(super) unsafe fn set_window_subclass(
        &self,
        hwnd: HWND,
        proc_: SUBCLASSPROC,
        id: usize,
        data: usize,
    ) -> bool {
        // SAFETY: forwarded to the caller.
        unsafe { (self.set_window_subclass)(hwnd, proc_, id, data) }.as_bool()
    }

    /// `RemoveWindowSubclass`.
    ///
    /// # Safety
    /// As [`Comctl32::set_window_subclass`].
    pub(super) unsafe fn remove_window_subclass(
        &self,
        hwnd: HWND,
        proc_: SUBCLASSPROC,
        id: usize,
    ) -> bool {
        // SAFETY: forwarded to the caller.
        unsafe { (self.remove_window_subclass)(hwnd, proc_, id) }.as_bool()
    }

    /// `GetWindowSubclass`: whether `proc_` is installed on `hwnd` as `id`.
    pub(super) fn has_window_subclass(&self, hwnd: HWND, proc_: SUBCLASSPROC, id: usize) -> bool {
        let mut data = 0;
        // SAFETY: a query; `data` is valid for the write.
        unsafe { (self.get_window_subclass)(hwnd, proc_, id, &mut data) }.as_bool()
    }

    /// `DefSubclassProc`.
    ///
    /// # Safety
    /// Call only from inside a subclass procedure, with its arguments.
    pub(super) unsafe fn def_subclass_proc(
        &self,
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        // SAFETY: forwarded to the caller.
        unsafe { (self.def_subclass_proc)(hwnd, msg, wparam, lparam) }
    }

    /// Whether `TaskDialogIndirect` is available (comctl32 6.0).
    pub(super) fn has_task_dialog(&self) -> bool {
        self.task_dialog_indirect.is_some()
    }

    /// `TaskDialogIndirect`; `None` without comctl32 6.0.
    ///
    /// # Safety
    /// `config` must be fully initialized, with every pointer in it valid
    /// for the call; runs a modal loop on this thread.
    pub(super) unsafe fn task_dialog_indirect(
        &self,
        config: &windows::Win32::UI::Controls::TASKDIALOGCONFIG,
    ) -> Option<(HRESULT, i32, bool)> {
        let f = self.task_dialog_indirect?;
        let mut button = 0i32;
        // The verification checkbox's state as the dialog closed.
        let mut verified = windows::core::BOOL(0);
        // SAFETY: forwarded to the caller; the out-pointers are valid.
        let hr = unsafe { f(config, &mut button, std::ptr::null_mut(), &mut verified) };
        Some((hr, button, verified.as_bool()))
    }

    /// The loaded comctl32's `(major, minor)` version from `DllGetVersion`.
    pub(super) fn version(&self) -> Option<(u32, u32)> {
        let get = self.dll_get_version?;
        let mut info = DLLVERSIONINFO {
            cbSize: std::mem::size_of::<DLLVERSIONINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: info is valid for writes and its cbSize is set.
        unsafe { get(&mut info) }
            .is_ok()
            .then_some((info.dwMajorVersion, info.dwMinorVersion))
    }
}

thread_local! {
    /// This thread's comctl32 6.0 activation, shared by every session on
    /// the thread.
    static THREAD_STYLES: RefCell<ThreadStyles> = const {
        RefCell::new(ThreadStyles {
            users: 0,
            context: None,
        })
    };
}

struct ThreadStyles {
    /// Live [`VisualStyles`] guards on this thread.
    users: usize,
    /// The activated context and its cookie, while `users > 0` (unless
    /// creating or activating it failed).
    context: Option<(HANDLE, usize)>,
}

/// A use of this thread's comctl32 6.0 activation context. The context is
/// created, or taken over from the caller if it has one
/// ([`callers_context`]), and activated once per thread, by the first guard, and
/// deactivated when the last guard drops — so sessions on one thread may
/// overlap and end in any order without ever deactivating a cookie that is
/// not on top of the activation stack (`STATUS_SXS_EARLY_DEACTIVATION`).
/// Not `Send`: activation belongs to the thread.
pub(super) struct VisualStyles {
    _not_send: std::marker::PhantomData<*const ()>,
}

impl VisualStyles {
    /// Activate comctl32 6.0 on this thread (or join the activation already
    /// in place), load comctl32 and register the common control classes.
    /// Never fails for want of a context: without one the backend keeps
    /// working with whatever comctl32 the process loads (5.x unless the app
    /// has a manifest), and [`Comctl32::version`] tells.
    pub(super) fn activate() -> Result<Self, String> {
        THREAD_STYLES.with(|t| {
            let mut t = t.borrow_mut();
            if t.users == 0 {
                t.context = callers_context()
                    .or_else(create_context)
                    .and_then(activate_context);
            }
            t.users += 1;
        });
        // Constructed before loading, so a failure below still releases
        // this use.
        let styles = VisualStyles {
            _not_send: std::marker::PhantomData,
        };
        load_comctl32()?;
        Ok(styles)
    }

    /// The activation context this thread's sessions share, if any.
    #[cfg(test)]
    pub(super) fn thread_context() -> Option<HANDLE> {
        THREAD_STYLES.with(|t| t.borrow().context.map(|(handle, _)| handle))
    }
}

/// This thread's activation, for a fiber of it (`driver_fiber.rs`): each
/// fiber has an activation stack of its own. Ends with the guard, which
/// must be dropped on the fiber.
pub(super) fn on_this_fiber() -> Option<FiberStyles> {
    let handle = THREAD_STYLES.with(|t| t.borrow().context.map(|(handle, _)| handle))?;
    let mut cookie = 0usize;
    // SAFETY: the live context the thread's sessions share; cookie is valid
    // for writes.
    unsafe { ActivateActCtx(Some(handle), &mut cookie) }.ok()?;
    Some(FiberStyles(cookie))
}

pub(super) struct FiberStyles(usize);

impl Drop for FiberStyles {
    fn drop(&mut self) {
        // SAFETY: the cookie from `on_this_fiber`, on the same fiber.
        unsafe {
            let _ = DeactivateActCtx(0, self.0);
        }
    }
}

fn activate_context(handle: HANDLE) -> Option<(HANDLE, usize)> {
    let mut cookie = 0usize;
    // SAFETY: handle is a live activation context; cookie is valid for
    // writes.
    match unsafe { ActivateActCtx(Some(handle), &mut cookie) } {
        Ok(()) => Some((handle, cookie)),
        Err(e) => {
            eprintln!("aluminium: activating the comctl32 6.0 context failed: {e}");
            // SAFETY: handle came from CreateActCtxW and is unused.
            unsafe { ReleaseActCtx(handle) };
            None
        }
    }
}

impl Drop for VisualStyles {
    fn drop(&mut self) {
        let last = THREAD_STYLES.with(|t| {
            let mut t = t.borrow_mut();
            t.users -= 1;
            if t.users == 0 {
                t.context.take()
            } else {
                None
            }
        });
        if let Some((handle, cookie)) = last {
            // SAFETY: the one cookie this thread's guards share, from
            // ActivateActCtx on this thread (the type is !Send). Contexts
            // the host activated later must be gone by now (it owns that
            // stack order).
            unsafe {
                let _ = DeactivateActCtx(0, cookie);
                ReleaseActCtx(handle);
            }
        }
    }
}

/// The context that the caller activated on this thread, if it has comctl32
/// 6.0. Windows looks into the topmost context alone (and the program's), so
/// one of ours over it would hide what else it has, as WinUI's classes.
fn callers_context() -> Option<HANDLE> {
    let mut handle = HANDLE::default();
    // SAFETY: handle is valid for writes. The reference this adds is the one
    // that the last guard gives back.
    unsafe { GetCurrentActCtx(&mut handle) }.ok()?;
    if handle.is_invalid() || handle.0.is_null() {
        return None;
    }
    // `ACTIVATION_CONTEXT_SECTION_DLL_REDIRECTION`. The context itself has to
    // name it: behind all others Windows has one of its own, with version 5.
    if context_with(2, w!("comctl32.dll")) == Some(handle) {
        return Some(handle);
    }
    // SAFETY: the reference of above.
    unsafe { ReleaseActCtx(handle) };
    None
}

/// The activation context that has `name` in a section
/// (`ACTIVATION_CONTEXT_SECTION_*`, WinNT.h): this thread's topmost, or else
/// the null handle for the program's or Windows' own. `None` if none has it.
pub(super) fn context_with(section: u32, name: PCWSTR) -> Option<HANDLE> {
    #[link(name = "kernel32")]
    extern "system" {
        fn FindActCtxSectionStringW(
            flags: u32,
            extension: *const c_void,
            section: u32,
            string: PCWSTR,
            found: *mut usize,
        ) -> i32;
    }
    /// `FIND_ACTCTX_SECTION_KEY_RETURN_HACTCTX` (WinBase.h).
    const RETURN_CONTEXT: u32 = 1;
    // `ACTCTX_SECTION_KEYED_DATA` of 64-bit Windows, 112 bytes: its size
    // first, the context eighth.
    let mut found = [0usize; 14];
    found[0] = std::mem::size_of_val(&found);
    // SAFETY: `name` ends in a zero; `found` says its own size and is as
    // aligned as the structure. The handle that comes back has a reference,
    // which goes again at once: it is only compared.
    unsafe {
        let data = found.as_mut_ptr();
        if FindActCtxSectionStringW(RETURN_CONTEXT, std::ptr::null(), section, name, data) == 0 {
            return None;
        }
        let context = HANDLE(found[7] as *mut c_void);
        if !context.0.is_null() {
            ReleaseActCtx(context);
        }
        Some(context)
    }
}

/// Create the comctl32 6.0 activation context: from `shell32.dll`'s
/// manifest resource first, else from a manifest file in the temp dir.
fn create_context() -> Option<HANDLE> {
    let mut system_dir = [0u16; 260];
    // SAFETY: the buffer is valid for writes of its length.
    let len = unsafe { GetSystemDirectoryW(Some(&mut system_dir)) } as usize;
    if len > 0 && len < system_dir.len() {
        let source = w!("shell32.dll");
        let ctx = ACTCTXW {
            cbSize: std::mem::size_of::<ACTCTXW>() as u32,
            dwFlags: ACTCTX_FLAG_RESOURCE_NAME_VALID | ACTCTX_FLAG_ASSEMBLY_DIRECTORY_VALID,
            lpSource: source,
            lpAssemblyDirectory: PCWSTR(system_dir.as_ptr()),
            // MAKEINTRESOURCEW(124).
            lpResourceName: PCWSTR(SHELL32_COMCTL6_MANIFEST as *const u16),
            ..Default::default()
        };
        // SAFETY: every pointer in ctx outlives the call.
        if let Ok(handle) = unsafe { CreateActCtxW(&ctx) } {
            return Some(handle);
        }
    }

    let path = std::env::temp_dir().join("aluminium-comctl32-v6.manifest");
    let up_to_date = std::fs::read_to_string(&path).is_ok_and(|s| s == COMCTL6_MANIFEST);
    if !up_to_date {
        if let Err(e) = std::fs::write(&path, COMCTL6_MANIFEST) {
            eprintln!("aluminium: writing the comctl32 6.0 manifest failed: {e}");
            return None;
        }
    }
    let path_w: Vec<u16> = path
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let ctx = ACTCTXW {
        cbSize: std::mem::size_of::<ACTCTXW>() as u32,
        lpSource: PCWSTR(path_w.as_ptr()),
        ..Default::default()
    };
    // SAFETY: path_w outlives the call.
    match unsafe { CreateActCtxW(&ctx) } {
        Ok(handle) => Some(handle),
        Err(e) => {
            eprintln!("aluminium: creating the comctl32 6.0 activation context failed: {e}");
            None
        }
    }
}

/// Load comctl32 under the current activation context, resolve its
/// functions once per process, and register the control classes.
fn load_comctl32() -> Result<(), String> {
    // SAFETY: plain library load; the module stays loaded for the process.
    let module = unsafe { LoadLibraryW(w!("comctl32.dll")) }
        .map_err(|e| format!("loading comctl32.dll failed: {e}"))?;
    if COMCTL32.get().is_none() {
        let table = resolve(module)?;
        let _ = COMCTL32.set(table);
    }
    let init: InitCommonControlsExFn = proc_address(module, s!("InitCommonControlsEx"))?;
    let icc = INITCOMMONCONTROLSEX {
        dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_BAR_CLASSES
            | ICC_PROGRESS_CLASS
            | ICC_STANDARD_CLASSES
            | ICC_UPDOWN_CLASS
            | ICC_TAB_CLASSES, // tooltips
    };
    // SAFETY: icc is fully initialized and outlives the call. On failure
    // the control classes still register on first use; real problems
    // surface at control creation, which is checked.
    unsafe {
        let _ = init(&icc);
    }
    Ok(())
}

fn resolve(module: HMODULE) -> Result<Comctl32, String> {
    Ok(Comctl32 {
        set_window_subclass: proc_address(module, s!("SetWindowSubclass"))?,
        remove_window_subclass: proc_address(module, s!("RemoveWindowSubclass"))?,
        get_window_subclass: proc_address(module, s!("GetWindowSubclass"))?,
        def_subclass_proc: proc_address(module, s!("DefSubclassProc"))?,
        dll_get_version: proc_address(module, s!("DllGetVersion")).ok(),
        task_dialog_indirect: proc_address(module, s!("TaskDialogIndirect")).ok(),
    })
}

/// Resolve an export as a function pointer of type `F`.
fn proc_address<F: Copy>(module: HMODULE, name: windows::core::PCSTR) -> Result<F, String> {
    assert_eq!(
        std::mem::size_of::<F>(),
        std::mem::size_of::<*const c_void>()
    );
    // SAFETY: name is a NUL-terminated literal; module is loaded.
    let address = unsafe { GetProcAddress(module, name) };
    match address {
        // SAFETY: F is a function-pointer type of the export's documented
        // signature (the size is asserted above).
        Some(f) => Ok(unsafe { std::mem::transmute_copy::<_, F>(&f) }),
        None => Err(format!(
            "comctl32.dll has no export {}",
            // SAFETY: name is a NUL-terminated literal.
            unsafe { name.to_string() }.unwrap_or_default()
        )),
    }
}

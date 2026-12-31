//! The annotation service (`IAccPropServices`): a name, a role or a state
//! given to a window for UI Automation. What the widgets are given is
//! `a11y.rs`.
//!
//! The first annotation of a process has to come before its first WebView2:
//! after one, Windows says that each annotation is set and sets none, for as
//! long as the process lives. So the service comes with a first annotation
//! (`annotate_once`), and a content asks for it before it makes a web view
//! ([`Shell::before_a_web_view`](super::line::Shell::before_a_web_view)).

use super::kit::Kit;
use super::util::session_com;

use windows::core::{w, Interface, GUID, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    AccessibleObjectFromWindow, CLSID_AccPropServices, IAccPropServices, IAccessible,
    PROPID_ACC_NAME,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, CHILDID_SELF, OBJID_CLIENT, WINDOW_EX_STYLE, WS_POPUP,
};

/// The annotation service, created on first use.
pub(super) fn services(kit: &Kit) -> Option<IAccPropServices> {
    if let Some(s) = kit.acc_props.borrow().as_ref() {
        return Some(s.clone());
    }
    session_com(kit);
    // SAFETY: standard in-process activation of a system COM class.
    let created: windows::core::Result<IAccPropServices> =
        unsafe { CoCreateInstance(&CLSID_AccPropServices, None, CLSCTX_INPROC_SERVER) };
    let services = created.ok()?;
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| annotate_once(&services));
    *kit.acc_props.borrow_mut() = Some(services.clone());
    Some(services)
}

/// The process's first annotation, on a window that is never shown. Says so if
/// it is lost: then someone else made a web view before.
fn annotate_once(services: &IAccPropServices) {
    // SAFETY: a system class, and a window that is gone when this returns.
    unsafe {
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            None,
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        );
        let Ok(hwnd) = hwnd else {
            return;
        };
        set_str(services, hwnd, PROPID_ACC_NAME, Some("first"));
        if name_of(hwnd).is_ok_and(|name| name != "first") {
            eprintln!(
                "aluminium-windows: this process made a WebView2 before Aluminium started. \
                 Roles, names and states are missing for assistive technology \
                 (see the crate's documentation)"
            );
        }
        let _ = DestroyWindow(hwnd);
    }
}

/// The name assistive technology reads of `hwnd`, a window of this thread.
fn name_of(hwnd: HWND) -> windows::core::Result<String> {
    let mut object: Option<IAccessible> = None;
    // SAFETY: the object is written as the interface asked for; a COM call on
    // it.
    unsafe {
        AccessibleObjectFromWindow(
            hwnd,
            OBJID_CLIENT.0 as u32,
            &IAccessible::IID,
            (&raw mut object).cast(),
        )?;
        let object = object.ok_or_else(windows::core::Error::empty)?;
        let name = object.get_accName(&VARIANT::from(CHILDID_SELF as i32))?;
        Ok(name.to_string())
    }
}

/// Give a window that is not a widget (the command bar's search field) an
/// accessible name.
pub(super) fn name_window(kit: &Kit, hwnd: HWND, name: &str) {
    if let Some(services) = services(kit) {
        set_str(&services, hwnd, PROPID_ACC_NAME, non_empty(name));
    }
}

pub(super) fn non_empty(s: &str) -> Option<&str> {
    (!s.is_empty()).then_some(s)
}

pub(super) fn set_str(services: &IAccPropServices, hwnd: HWND, prop: GUID, value: Option<&str>) {
    match value {
        Some(value) => {
            let wide: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
            // SAFETY: hwnd is a live window of this thread; the string
            // outlives the call (the service copies it).
            unsafe {
                let _ = services.SetHwndPropStr(
                    hwnd,
                    OBJID_CLIENT.0 as u32,
                    CHILDID_SELF,
                    prop,
                    PCWSTR(wide.as_ptr()),
                );
            }
        }
        None => clear(services, hwnd, prop),
    }
}

pub(super) fn set(services: &IAccPropServices, hwnd: HWND, prop: GUID, value: VARIANT) {
    // SAFETY: hwnd is a live window of this thread; the variant outlives
    // the call.
    unsafe {
        let _ = services.SetHwndProp(hwnd, OBJID_CLIENT.0 as u32, CHILDID_SELF, prop, &value);
    }
}

pub(super) fn clear(services: &IAccPropServices, hwnd: HWND, prop: GUID) {
    // SAFETY: hwnd is a live window of this thread.
    unsafe {
        let _ = services.ClearHwndProps(hwnd, OBJID_CLIENT.0 as u32, CHILDID_SELF, &[prop]);
    }
}

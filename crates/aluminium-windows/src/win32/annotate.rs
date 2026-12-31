//! The annotation service (`IAccPropServices`): a name, a role or a state
//! given to a window for UI Automation. What the widgets are given is
//! `a11y.rs`.

use super::kit::Kit;
use super::util::session_com;

use windows::core::{GUID, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{CLSID_AccPropServices, IAccPropServices, PROPID_ACC_NAME};
use windows::Win32::UI::WindowsAndMessaging::{CHILDID_SELF, OBJID_CLIENT};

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
    *kit.acc_props.borrow_mut() = Some(services.clone());
    Some(services)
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

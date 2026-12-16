//! UI Automation for an alert drawn inside its window (`drawn_alert.rs`).
//!
//! The dialog is a captionless popup, which the system's window proxy
//! reports as a pane, and a screen reader would not announce it. Its root
//! provider makes it what WinUI's `ContentDialog` is to a screen reader: a
//! window that is a dialog, named by the alert's title. The window proxy
//! (the host provider) still gives everything else: the bounds, the focus
//! and the controls inside, in order.

use windows::core::{implement, IUnknown, Result, BSTR};
use windows::Win32::Foundation::{E_NOINTERFACE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    IRawElementProviderSimple, IRawElementProviderSimple_Impl, ProviderOptions,
    ProviderOptions_ServerSideProvider, UIA_ControlTypePropertyId, UIA_IsDialogPropertyId,
    UIA_LocalizedControlTypePropertyId, UIA_NamePropertyId, UIA_WindowControlTypeId,
    UIA_Window_WindowOpenedEventId, UiaClientsAreListening, UiaHostProviderFromHwnd,
    UiaRaiseAutomationEvent, UiaReturnRawElementProvider, UiaRootObjectId, UIA_PATTERN_ID,
    UIA_PROPERTY_ID,
};

/// The root provider of a drawn alert's dialog. Plain data, so UI
/// Automation may call it from any thread.
#[implement(IRawElementProviderSimple)]
struct Dialog {
    /// The dialog (`HWND` as an integer: the provider is agile).
    hwnd: isize,
    title: String,
}

impl IRawElementProviderSimple_Impl for Dialog_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, _pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        Err(E_NOINTERFACE.into())
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        Ok(match property {
            p if p == UIA_ControlTypePropertyId => VARIANT::from(UIA_WindowControlTypeId.0),
            p if p == UIA_LocalizedControlTypePropertyId => VARIANT::from(BSTR::from("dialog")),
            p if p == UIA_IsDialogPropertyId => VARIANT::from(true),
            p if p == UIA_NamePropertyId => VARIANT::from(BSTR::from(self.title.as_str())),
            // The host provider's.
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        // SAFETY: the dialog is live while UI Automation queries it.
        unsafe { UiaHostProviderFromHwnd(HWND(self.hwnd as *mut _)) }
    }
}

/// Answer `WM_GETOBJECT` for dialog `hwnd` of the alert titled `title`:
/// its provider for UI Automation's root-object request, `None` for
/// another object.
pub(super) fn get_object(
    hwnd: HWND,
    title: &str,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    if lparam.0 as i32 != UiaRootObjectId {
        return None;
    }
    let provider: IRawElementProviderSimple = Dialog {
        hwnd: hwnd.0 as isize,
        title: title.to_owned(),
    }
    .into();
    // SAFETY: the documented reply to WM_GETOBJECT for UiaRootObjectId.
    Some(unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, &provider) })
}

/// Tell UI Automation's clients that dialog `hwnd`, the alert titled
/// `title`, opened: a window that is a dialog raises `WindowOpened`, which
/// a screen reader announces (the system raises it for a task dialog).
pub(super) fn raise_opened(hwnd: HWND, title: &str) {
    // SAFETY: a plain query.
    if !unsafe { UiaClientsAreListening() }.as_bool() {
        return;
    }
    let provider: IRawElementProviderSimple = Dialog {
        hwnd: hwnd.0 as isize,
        title: title.to_owned(),
    }
    .into();
    // SAFETY: the provider of the live dialog.
    let _ = unsafe { UiaRaiseAutomationEvent(&provider, UIA_Window_WindowOpenedEventId) };
}

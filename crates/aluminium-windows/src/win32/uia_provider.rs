//! UI Automation properties that Win32 controls and annotations cannot
//! give: a heading's level.
//!
//! UIA has no heading control type; a heading is an element with a
//! `HeadingLevel` (`UIA_HeadingLevelPropertyId`). A widget with the
//! `Heading` role answers UIA's root-object request (`WM_GETOBJECT` with
//! `UiaRootObjectId`) with a server-side provider that reports
//! `HeadingLevel1` (Aluminium has no levels) and nothing else: UIA takes
//! every other property from the window's host provider and the MSAA
//! proxy, annotations included, as before.

use windows::core::{implement, IUnknown, Result};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    HeadingLevel1, IRawElementProviderSimple, IRawElementProviderSimple_Impl, ProviderOptions,
    ProviderOptions_ServerSideProvider, ProviderOptions_UseComThreading,
    UIA_HeadingLevelPropertyId, UiaHostProviderFromHwnd, UiaReturnRawElementProvider,
    UiaRootObjectId, UIA_PATTERN_ID, UIA_PROPERTY_ID,
};

#[implement(IRawElementProviderSimple)]
struct HeadingProvider {
    /// The heading's window (a handle is not Send; only passed to UIA).
    hwnd: isize,
}

impl IRawElementProviderSimple_Impl for HeadingProvider_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading)
    }

    fn GetPatternProvider(&self, _pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        // No patterns of its own: a null provider with S_OK.
        Err(windows::core::Error::empty())
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        Ok(if property == UIA_HeadingLevelPropertyId {
            VARIANT::from(HeadingLevel1.0)
        } else {
            // Empty: UIA asks the host provider and the MSAA proxy.
            VARIANT::default()
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        // SAFETY: the window is live while UIA queries its provider.
        unsafe { UiaHostProviderFromHwnd(HWND(self.hwnd as *mut _)) }
    }
}

/// Answer `WM_GETOBJECT` for a heading's window: the heading provider for
/// UIA's root-object request, `None` for any other object.
pub(super) fn get_object(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    if lparam.0 as i32 != UiaRootObjectId {
        return None;
    }
    let provider: IRawElementProviderSimple = HeadingProvider {
        hwnd: hwnd.0 as isize,
    }
    .into();
    // SAFETY: the documented reply to WM_GETOBJECT for UiaRootObjectId.
    Some(unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, &provider) })
}

/// Release what UIA holds for `hwnd`'s provider; call as the window is
/// destroyed.
pub(super) fn disconnect(hwnd: HWND) {
    // SAFETY: the documented release, with no provider.
    unsafe {
        UiaReturnRawElementProvider(hwnd, WPARAM(0), LPARAM(0), None);
    }
}

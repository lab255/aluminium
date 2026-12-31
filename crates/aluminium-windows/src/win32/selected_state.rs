//! `AccessibilitySelected` on a native control: a button or a field that
//! stands for a chosen row.
//!
//! A native control's accessible object is the system's, so `selected` can
//! only be annotated (`IAccPropServices`), and an annotated state replaces
//! the whole live one: whether the control has the focus, is disabled, is
//! checked or has its list open. So the annotation is no value but a server:
//! asked for the state, it reads the live one and adds the selected bits.

use super::Win32Content;
use windows::core::{implement, Interface, Result, BOOL, GUID};
use windows::Win32::Foundation::{E_POINTER, HWND};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CreateStdAccessibleObject, IAccPropServer, IAccPropServer_Impl, IAccessible, PROPID_ACC_STATE,
};
use windows::Win32::UI::WindowsAndMessaging::{CHILDID_SELF, OBJID_CLIENT};

/// `STATE_SYSTEM_SELECTED` and `STATE_SYSTEM_SELECTABLE`.
const SELECTED: i32 = 0x2 | 0x20_0000;
/// `STATE_SYSTEM_UNAVAILABLE`, and `STATE_SYSTEM_FOCUSABLE`, which the
/// system's object keeps beside it.
const UNAVAILABLE: i32 = 0x1;
const FOCUSABLE: i32 = 0x10_0000;

/// Say that native control `hwnd` is selected (`on`), or let its state be
/// the system's.
pub(super) fn annotate(shared: &Win32Content, hwnd: HWND, on: bool) {
    if on {
        let server = SelectedState(hwnd.0 as isize).into();
        super::a11y::serve_property(shared, hwnd, PROPID_ACC_STATE, &server);
    } else {
        super::a11y::clear_property(shared, hwnd, PROPID_ACC_STATE);
    }
}

/// The state of the window it names, and selected.
#[implement(IAccPropServer, Agile = false)]
struct SelectedState(isize);

#[allow(non_snake_case)]
impl IAccPropServer_Impl for SelectedState_Impl {
    fn GetPropValue(
        &self,
        _pidstring: *const u8,
        _dwidstringlen: u32,
        idprop: &GUID,
        pvarvalue: *mut VARIANT,
        pfhasprop: *mut BOOL,
    ) -> Result<()> {
        if pvarvalue.is_null() || pfhasprop.is_null() {
            return Err(E_POINTER.into());
        }
        let state = (*idprop == PROPID_ACC_STATE).then(|| live(HWND(self.0 as *mut _)));
        let state = state.flatten().map(|live| {
            let kept = if live & UNAVAILABLE != 0 {
                !FOCUSABLE
            } else {
                !0
            };
            (live & kept) | SELECTED
        });
        // SAFETY: both are the caller's, to write a new value to.
        unsafe {
            pfhasprop.write(state.is_some().into());
            pvarvalue.write(state.map_or_else(VARIANT::default, VARIANT::from));
        }
        Ok(())
    }
}

/// What the system says the state of `hwnd` is now. Its own object reads
/// the window, and not the annotations.
fn live(hwnd: HWND) -> Option<i32> {
    let mut raw = std::ptr::null_mut();
    // SAFETY: `raw` receives a reference that is taken over at once.
    let state = unsafe {
        CreateStdAccessibleObject(hwnd, OBJID_CLIENT.0, &IAccessible::IID, &mut raw)
            .map(|()| IAccessible::from_raw(raw))
            .and_then(|object| object.get_accState(&VARIANT::from(CHILDID_SELF as i32)))
    };
    i32::try_from(&state.ok()?).ok()
}

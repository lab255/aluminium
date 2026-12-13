//! UI Automation properties that Win32 controls and annotations cannot
//! give: a heading's level.
//!
//! UIA has no heading control type; a heading is an element with a
//! `HeadingLevel` (`UIA_HeadingLevelPropertyId`). A widget with the
//! `Heading` role answers UIA's root-object request (`WM_GETOBJECT` with
//! `UiaRootObjectId`) with a server-side provider. A native provider
//! replaces the MSAA proxy (and so the `IAccPropServices` annotations) for
//! that window, so the provider reports, from the widget's current props,
//! everything those gave: a Text control type with the localized type
//! "heading", `HeadingLevel1` (Aluminium has no levels), the name, help
//! text and automation id, hidden as not a control or content element, and
//! Invoke when the surface is clickable. The rest (bounds, enabled, focus)
//! comes from the window's host provider.
//!
//! A web view's host window answers the same way with a Document control
//! type (the dump's web area): UIA reports a plain window as a pane, and
//! its MSAA role annotation does not change the control type.

use std::rc::{Rc, Weak};

use aluminium_core::protocol::WidgetId;
use windows::core::{implement, IUnknown, IUnknownImpl, Interface, Result, BSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    HeadingLevel1, IInvokeProvider, IInvokeProvider_Impl, IRawElementProviderSimple,
    IRawElementProviderSimple_Impl, ProviderOptions, ProviderOptions_ServerSideProvider,
    ProviderOptions_UseComThreading, UIA_AutomationIdPropertyId, UIA_ControlTypePropertyId,
    UIA_DocumentControlTypeId, UIA_HeadingLevelPropertyId, UIA_HelpTextPropertyId,
    UIA_InvokePatternId, UIA_IsContentElementPropertyId, UIA_IsControlElementPropertyId,
    UIA_LocalizedControlTypePropertyId, UIA_NamePropertyId, UIA_TextControlTypeId,
    UiaHostProviderFromHwnd, UiaReturnRawElementProvider, UiaRootObjectId, UIA_PATTERN_ID,
    UIA_PROPERTY_ID,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use super::a11y::{effectively_hidden, HEADING_CONTROL_TYPE};
use super::state::Shared;
use super::util::key;

/// The heading provider. UIA calls it on the UI thread
/// (`ProviderOptions_UseComThreading` in this single-threaded apartment),
/// where the session state lives.
#[implement(IRawElementProviderSimple, IInvokeProvider)]
struct HeadingProvider {
    /// The heading's window.
    hwnd: isize,
    shared: Weak<Shared>,
    /// What the window is: a heading, or a web view's host.
    role: Role,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Heading,
    WebArea,
}

impl HeadingProvider {
    fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut _)
    }

    /// Read the widget's current state, while the session and widget live.
    fn with_widget<T>(&self, f: impl FnOnce(&Shared, WidgetId) -> T) -> Option<T> {
        let shared = self.shared.upgrade()?;
        let id = shared
            .state
            .borrow()
            .widget_ids
            .get(&key(self.hwnd()))
            .copied()?;
        Some(f(&shared, id))
    }
}

fn text(s: &str) -> VARIANT {
    if s.is_empty() {
        VARIANT::default()
    } else {
        VARIANT::from(BSTR::from(s))
    }
}

impl IRawElementProviderSimple_Impl for HeadingProvider_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading)
    }

    fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        let clickable = self
            .with_widget(|shared, id| {
                shared
                    .state
                    .borrow()
                    .widgets
                    .get(&id.0)
                    .is_some_and(|w| w.clickable)
            })
            .unwrap_or(false);
        if pattern == UIA_InvokePatternId && clickable && self.role == Role::Heading {
            let invoke: IInvokeProvider = self.to_interface();
            return invoke.cast();
        }
        // No such pattern: a null provider with S_OK.
        Err(windows::core::Error::empty())
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let value = self.with_widget(|shared, id| {
            let st = shared.state.borrow();
            let Some(w) = st.widgets.get(&id.0) else {
                return VARIANT::default();
            };
            match property {
                p if p == UIA_HeadingLevelPropertyId && self.role == Role::Heading => {
                    VARIANT::from(HeadingLevel1.0)
                }
                p if p == UIA_ControlTypePropertyId => VARIANT::from(match self.role {
                    Role::Heading => UIA_TextControlTypeId.0,
                    Role::WebArea => UIA_DocumentControlTypeId.0,
                }),
                p if p == UIA_LocalizedControlTypePropertyId && self.role == Role::Heading => {
                    text(HEADING_CONTROL_TYPE)
                }
                p if p == UIA_NamePropertyId => text(&w.a11y.label),
                p if p == UIA_HelpTextPropertyId => text(&w.a11y.help),
                p if p == UIA_AutomationIdPropertyId => text(&w.a11y.identifier),
                p if p == UIA_IsControlElementPropertyId || p == UIA_IsContentElementPropertyId => {
                    VARIANT::from(!effectively_hidden(&st, id))
                }
                // Empty: UIA asks the host provider.
                _ => VARIANT::default(),
            }
        });
        Ok(value.unwrap_or_default())
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        // SAFETY: the window is live while UIA queries its provider.
        unsafe { UiaHostProviderFromHwnd(self.hwnd()) }
    }
}

impl IInvokeProvider_Impl for HeadingProvider_Impl {
    fn Invoke(&self) -> Result<()> {
        // As the clickable surface's MSAA default action: one Clicked,
        // delivered through the surface's own message handling.
        // SAFETY: posting to the heading's window.
        unsafe {
            PostMessageW(
                Some(self.hwnd()),
                super::surface_acc::invoke_message(),
                WPARAM(0),
                LPARAM(0),
            )
        }
    }
}

/// Answer `WM_GETOBJECT` for a heading's window: the heading provider for
/// UIA's root-object request, `None` for any other object.
pub(super) fn get_object(
    shared: &Rc<Shared>,
    hwnd: HWND,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    root_object(shared, hwnd, wparam, lparam, Role::Heading)
}

/// Answer `WM_GETOBJECT` for a web view's host window: a provider with
/// the Document control type for UIA's root-object request.
pub(super) fn get_web_area_object(
    shared: &Rc<Shared>,
    hwnd: HWND,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    root_object(shared, hwnd, wparam, lparam, Role::WebArea)
}

fn root_object(
    shared: &Rc<Shared>,
    hwnd: HWND,
    wparam: WPARAM,
    lparam: LPARAM,
    role: Role,
) -> Option<LRESULT> {
    if lparam.0 as i32 != UiaRootObjectId {
        return None;
    }
    let provider: IRawElementProviderSimple = HeadingProvider {
        hwnd: hwnd.0 as isize,
        shared: Rc::downgrade(shared),
        role,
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

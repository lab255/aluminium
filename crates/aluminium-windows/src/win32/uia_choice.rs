//! UI Automation for a themed radio group or segmented control: a surface
//! with the `RadioGroup` role that carries its options (`Items`) and the
//! selected one (`Selected`).
//!
//! Its parts are drawn surfaces hidden from assistive technology, and a
//! plain window is only a Group to UIA. This provider makes the group a
//! fragment root with the Selection pattern, and each option a RadioButton
//! fragment with the SelectionItem pattern, as a native group of radio
//! buttons appears: the options' names, which one is selected, their
//! bounds, and choosing one. Choosing goes through the app's core as a
//! click on the option does.
//!
//! The provider replaces the window's MSAA proxy, so like the others
//! (`uia_provider.rs`) it reports the name, help and automation id itself.

use std::rc::{Rc, Weak};

use aluminium_core::protocol::{AccessibilityRole, NativeParent, WidgetId, WidgetKind};

use super::a11y::effectively_hidden;
use super::state::{Shared, State};
use super::uia_provider::text;
use super::util::key;

use windows::core::{implement, IUnknown, IUnknownImpl, Interface, Result, BOOL};
use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Variant::{VARIANT, VT_I4, VT_UNKNOWN};
use windows::Win32::UI::Accessibility::{
    IRawElementProviderFragment, IRawElementProviderFragmentRoot,
    IRawElementProviderFragmentRoot_Impl, IRawElementProviderFragment_Impl,
    IRawElementProviderSimple, IRawElementProviderSimple_Impl, ISelectionItemProvider,
    ISelectionItemProvider_Impl, ISelectionProvider, ISelectionProvider_Impl, NavigateDirection,
    NavigateDirection_FirstChild, NavigateDirection_LastChild, NavigateDirection_NextSibling,
    NavigateDirection_Parent, NavigateDirection_PreviousSibling, ProviderOptions,
    ProviderOptions_ServerSideProvider, ProviderOptions_UseComThreading,
    UIA_AutomationIdPropertyId, UIA_ControlTypePropertyId, UIA_GroupControlTypeId,
    UIA_HasKeyboardFocusPropertyId, UIA_HelpTextPropertyId, UIA_IsContentElementPropertyId,
    UIA_IsControlElementPropertyId, UIA_IsEnabledPropertyId, UIA_IsRequiredForFormPropertyId,
    UIA_NamePropertyId, UIA_RadioButtonControlTypeId, UIA_SelectionItemPatternId,
    UIA_SelectionItem_ElementSelectedEventId, UIA_SelectionPatternId, UiaAppendRuntimeId,
    UiaClientsAreListening, UiaHostProviderFromHwnd, UiaRaiseAutomationEvent, UiaRect,
    UiaReturnRawElementProvider, UiaRootObjectId, UIA_E_ELEMENTNOTENABLED, UIA_E_INVALIDOPERATION,
    UIA_PATTERN_ID, UIA_PROPERTY_ID,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, PostMessageW};

/// The group `hwnd` of `shared`'s session.
#[derive(Clone)]
struct Group {
    hwnd: isize,
    shared: Weak<Shared>,
}

/// What the group reports, read from its widget.
struct Choice {
    items: Vec<String>,
    selected: usize,
    enabled: bool,
    label: String,
    help: String,
    identifier: String,
    shown: bool,
    required: bool,
    /// The windows the options are drawn in, if there is one for each.
    parts: Vec<HWND>,
}

/// Widget `id` as a themed choice, if it is one.
fn is_choice(st: &State, id: WidgetId) -> bool {
    st.widgets.get(&id.0).is_some_and(|w| {
        w.kind == WidgetKind::Surface
            && w.a11y.role == Some(AccessibilityRole::RadioGroup)
            && !w.a11y.themed.items.is_empty()
    })
}

impl Group {
    fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut _)
    }

    fn read(&self) -> Result<Choice> {
        let shared = self.shared.upgrade().ok_or(E_FAIL)?;
        let st = shared.state.borrow();
        let id = *st.widget_ids.get(&key(self.hwnd())).ok_or(E_FAIL)?;
        let w = st.widgets.get(&id.0).ok_or(E_FAIL)?;
        let a = &w.a11y;
        let parts: Vec<HWND> =
            super::order::document_children(&st, NativeParent::SurfaceContent(id))
                .into_iter()
                .filter_map(|c| st.widgets.get(&c.0))
                .filter(|c| c.kind == WidgetKind::Surface && !c.backdrop && !c.hidden)
                .map(|c| c.hwnd)
                .collect();
        Ok(Choice {
            selected: a.themed.selected,
            enabled: a.themed.enabled,
            label: a.label.clone(),
            help: a.help.clone(),
            identifier: a.identifier.clone(),
            shown: !effectively_hidden(&st, id),
            required: a.required,
            parts: if parts.len() == a.themed.items.len() {
                parts
            } else {
                Vec::new()
            },
            items: a.themed.items.clone(),
        })
    }

    fn root(&self) -> Root {
        Root {
            group: self.clone(),
        }
    }

    fn option(&self, index: usize) -> Item {
        Item {
            group: self.clone(),
            index,
        }
    }

    fn focused(&self) -> bool {
        // SAFETY: plain query.
        unsafe { GetFocus() == self.hwnd() }
    }
}

fn options() -> ProviderOptions {
    ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading
}

/// No element, pattern or value: a null answer with `S_OK`.
fn none<T>() -> Result<T> {
    Err(windows::core::Error::empty())
}

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IRawElementProviderFragmentRoot,
    ISelectionProvider,
    Agile = false
)]
struct Root {
    group: Group,
}

impl IRawElementProviderSimple_Impl for Root_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(options())
    }

    fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        if pattern == UIA_SelectionPatternId {
            let selection: ISelectionProvider = self.to_interface();
            return selection.cast();
        }
        none()
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let Ok(c) = self.group.read() else {
            return Ok(VARIANT::default());
        };
        Ok(match property {
            p if p == UIA_ControlTypePropertyId => VARIANT::from(UIA_GroupControlTypeId.0),
            p if p == UIA_NamePropertyId => text(&c.label),
            p if p == UIA_HelpTextPropertyId => text(&c.help),
            p if p == UIA_AutomationIdPropertyId => text(&c.identifier),
            p if p == UIA_IsEnabledPropertyId => VARIANT::from(c.enabled),
            p if p == UIA_IsControlElementPropertyId || p == UIA_IsContentElementPropertyId => {
                VARIANT::from(c.shown)
            }
            p if p == UIA_IsRequiredForFormPropertyId => VARIANT::from(c.required),
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        // SAFETY: the window is live while UIA queries its provider.
        unsafe { UiaHostProviderFromHwnd(self.group.hwnd()) }
    }
}

impl IRawElementProviderFragment_Impl for Root_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        // The window's host provider knows its parent and siblings.
        let c = self.group.read()?;
        if !c.shown || c.items.is_empty() {
            return none();
        }
        match direction {
            d if d == NavigateDirection_FirstChild => Ok(self.group.option(0).into()),
            d if d == NavigateDirection_LastChild => {
                Ok(self.group.option(c.items.len() - 1).into())
            }
            _ => none(),
        }
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        // The host provider's.
        Ok(std::ptr::null_mut())
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        Ok(UiaRect::default()) // the host provider's
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        // SAFETY: a live window of this thread.
        unsafe { SetFocus(Some(self.group.hwnd())) }.map(drop)
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(self.to_interface())
    }
}

impl IRawElementProviderFragmentRoot_Impl for Root_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        let c = self.group.read()?;
        let at = c.parts.iter().position(|part| {
            let r = screen_rect(*part);
            x >= r.left as f64 && x < r.right as f64 && y >= r.top as f64 && y < r.bottom as f64
        });
        match at {
            Some(index) => Ok(self.group.option(index).into()),
            None => Ok(self.to_interface()),
        }
    }

    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        let c = self.group.read()?;
        if self.group.focused() && c.selected < c.items.len() {
            return Ok(self.group.option(c.selected).into());
        }
        none()
    }
}

impl ISelectionProvider_Impl for Root_Impl {
    fn GetSelection(&self) -> Result<*mut SAFEARRAY> {
        let c = self.group.read()?;
        let selected: Option<IRawElementProviderSimple> =
            (c.selected < c.items.len()).then(|| self.group.option(c.selected).into());
        // SAFETY: the array takes its own reference; the caller frees it.
        unsafe {
            let array = SafeArrayCreateVector(VT_UNKNOWN, 0, selected.iter().count() as u32);
            if array.is_null() {
                return Err(E_FAIL.into());
            }
            if let Some(item) = selected {
                SafeArrayPutElement(array, &0, item.as_raw())?;
            }
            Ok(array)
        }
    }

    fn CanSelectMultiple(&self) -> Result<BOOL> {
        Ok(false.into())
    }

    fn IsSelectionRequired(&self) -> Result<BOOL> {
        Ok(true.into())
    }
}

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    ISelectionItemProvider,
    Agile = false
)]
struct Item {
    group: Group,
    index: usize,
}

impl IRawElementProviderSimple_Impl for Item_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(options())
    }

    fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        if pattern == UIA_SelectionItemPatternId {
            let item: ISelectionItemProvider = self.to_interface();
            return item.cast();
        }
        none()
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let Ok(c) = self.group.read() else {
            return Ok(VARIANT::default());
        };
        Ok(match property {
            p if p == UIA_ControlTypePropertyId => VARIANT::from(UIA_RadioButtonControlTypeId.0),
            p if p == UIA_NamePropertyId => text(c.items.get(self.index).map_or("", |s| s)),
            p if p == UIA_IsEnabledPropertyId => VARIANT::from(c.enabled),
            p if p == UIA_HasKeyboardFocusPropertyId => {
                VARIANT::from(self.group.focused() && c.selected == self.index)
            }
            p if p == UIA_IsControlElementPropertyId || p == UIA_IsContentElementPropertyId => {
                VARIANT::from(c.shown)
            }
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        none() // not a window of its own
    }
}

impl IRawElementProviderFragment_Impl for Item_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let to = match direction {
            d if d == NavigateDirection_Parent => return Ok(self.group.root().into()),
            d if d == NavigateDirection_NextSibling => Some(self.index + 1),
            d if d == NavigateDirection_PreviousSibling => self.index.checked_sub(1),
            _ => None,
        };
        let count = self.group.read()?.items.len();
        match to.filter(|to| *to < count) {
            Some(to) => Ok(self.group.option(to).into()),
            None => none(),
        }
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        let id = [UiaAppendRuntimeId as i32, self.index as i32 + 1];
        // SAFETY: an array of two i32, filled from live values; the caller
        // frees it.
        unsafe {
            let array = SafeArrayCreateVector(VT_I4, 0, id.len() as u32);
            if array.is_null() {
                return Err(E_FAIL.into());
            }
            for (i, part) in id.iter().enumerate() {
                SafeArrayPutElement(array, &(i as i32), part as *const i32 as *const _)?;
            }
            Ok(array)
        }
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        let c = self.group.read()?;
        Ok(c.parts
            .get(self.index)
            .map(|part| {
                let r = screen_rect(*part);
                UiaRect {
                    left: r.left as f64,
                    top: r.top as f64,
                    width: (r.right - r.left) as f64,
                    height: (r.bottom - r.top) as f64,
                }
            })
            .unwrap_or_default())
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        // The group has the focus for its options.
        // SAFETY: a live window of this thread.
        unsafe { SetFocus(Some(self.group.hwnd())) }.map(drop)
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(self.group.root().into())
    }
}

impl ISelectionItemProvider_Impl for Item_Impl {
    fn Select(&self) -> Result<()> {
        let c = self.group.read()?;
        if !c.enabled {
            return Err(windows::core::HRESULT(UIA_E_ELEMENTNOTENABLED as i32).into());
        }
        if self.index >= c.items.len() {
            return Err(E_INVALIDARG.into());
        }
        let part = c.parts.get(self.index).ok_or(E_FAIL)?;
        // As invoking a clickable surface does: one click, from the part's
        // own message handling.
        // SAFETY: posting to a live window.
        unsafe {
            PostMessageW(
                Some(*part),
                super::surface_acc::invoke_message(),
                WPARAM(0),
                LPARAM(0),
            )
        }
    }

    fn AddToSelection(&self) -> Result<()> {
        // One option at a time: adding is only possible when it is the one.
        if self.IsSelected()?.as_bool() {
            return Ok(());
        }
        Err(windows::core::HRESULT(UIA_E_INVALIDOPERATION as i32).into())
    }

    fn RemoveFromSelection(&self) -> Result<()> {
        Err(windows::core::HRESULT(UIA_E_INVALIDOPERATION as i32).into())
    }

    fn IsSelected(&self) -> Result<BOOL> {
        Ok((self.group.read()?.selected == self.index).into())
    }

    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        Ok(self.group.root().into())
    }
}

fn screen_rect(hwnd: HWND) -> RECT {
    let mut rect = RECT::default();
    // SAFETY: rect is valid for writes.
    let _ = unsafe { GetWindowRect(hwnd, &mut rect) };
    rect
}

fn group(shared: &Rc<Shared>, hwnd: HWND) -> Option<Group> {
    let st = shared.state.borrow();
    let id = *st.widget_ids.get(&key(hwnd))?;
    is_choice(&st, id).then(|| Group {
        hwnd: hwnd.0 as isize,
        shared: Rc::downgrade(shared),
    })
}

/// Answer `WM_GETOBJECT` for a themed choice's window: its provider for
/// UIA's root-object request, `None` for another object or window.
pub(super) fn get_object(
    shared: &Rc<Shared>,
    hwnd: HWND,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    if lparam.0 as i32 != UiaRootObjectId {
        return None;
    }
    let provider: IRawElementProviderSimple = group(shared, hwnd)?.root().into();
    // SAFETY: the documented reply to WM_GETOBJECT for UiaRootObjectId.
    Some(unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, &provider) })
}

/// Widget `id`'s selection changed: tell whoever listens which option is
/// selected now.
pub(super) fn selection_changed(shared: &Rc<Shared>, id: WidgetId) {
    // SAFETY: plain query.
    if !unsafe { UiaClientsAreListening() }.as_bool() {
        return;
    }
    let hwnd = shared.state.borrow().widgets.get(&id.0).map(|w| w.hwnd);
    let Some(group) = hwnd.and_then(|hwnd| group(shared, hwnd)) else {
        return;
    };
    let Ok(c) = group.read() else {
        return;
    };
    if c.selected < c.items.len() {
        let item: IRawElementProviderSimple = group.option(c.selected).into();
        // SAFETY: a provider of this thread; UIA takes its own reference.
        let _ = unsafe { UiaRaiseAutomationEvent(&item, UIA_SelectionItem_ElementSelectedEventId) };
    }
}

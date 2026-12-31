//! UI Automation for the drawn menu bar (`drawn_menu_bar.rs`), as WinUI's
//! `MenuBar` appears: a MenuBar whose children are its titles.
//!
//! * The strip window is a fragment root with the MenuBar control type.
//! * Each title shown is a virtual MenuItem with the ExpandCollapse
//!   pattern (expanded while its menu is open) and its access key (Alt and
//!   its first letter); "…" is one too, named "More".
//! * In bar mode the title the keyboard is on has the keyboard focus, and
//!   a focus event says so; entering and leaving bar mode raise menu mode
//!   start and end. The menus themselves are drawn menus, with their own
//!   provider (`drawn_menu_uia.rs`), or the system's.
//! * Behind a modal surface (an alert) a title neither expands nor
//!   collapses: `UIA_E_ELEMENTNOTENABLED`, as a press does nothing.
//!
//! An element made for one layout of the strip answers only while the
//! strip keeps it (`Strip::generation`).

use std::rc::Rc;

use aluminium_core::protocol::WindowId;

use super::drawn_menu_bar::{self as bar};
use super::state::Shared;
use super::ui_thread::{on_ui, session_ref, SessionRef};
use super::util::text_variant as text;
use crate::menu_bar_logic::Slot;

use windows::core::{implement, IUnknown, IUnknownImpl, Interface, Result};
use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Variant::{VARIANT, VT_I4};
use windows::Win32::UI::Accessibility::{
    ExpandCollapseState, ExpandCollapseState_Collapsed, ExpandCollapseState_Expanded,
    IExpandCollapseProvider, IExpandCollapseProvider_Impl, IRawElementProviderFragment,
    IRawElementProviderFragmentRoot, IRawElementProviderFragmentRoot_Impl,
    IRawElementProviderFragment_Impl, IRawElementProviderSimple, IRawElementProviderSimple_Impl,
    NavigateDirection, NavigateDirection_FirstChild, NavigateDirection_LastChild,
    NavigateDirection_NextSibling, NavigateDirection_Parent, NavigateDirection_PreviousSibling,
    ProviderOptions, ProviderOptions_ServerSideProvider, ProviderOptions_UseComThreading,
    StructureChangeType_ChildrenInvalidated, UIA_AccessKeyPropertyId,
    UIA_AutomationFocusChangedEventId, UIA_ControlTypePropertyId,
    UIA_ExpandCollapseExpandCollapseStatePropertyId, UIA_ExpandCollapsePatternId,
    UIA_HasKeyboardFocusPropertyId, UIA_IsContentElementPropertyId, UIA_IsControlElementPropertyId,
    UIA_IsEnabledPropertyId, UIA_IsKeyboardFocusablePropertyId, UIA_MenuBarControlTypeId,
    UIA_MenuItemControlTypeId, UIA_MenuModeEndEventId, UIA_MenuModeStartEventId,
    UIA_NamePropertyId, UiaAppendRuntimeId, UiaClientsAreListening, UiaHostProviderFromHwnd,
    UiaRaiseAutomationEvent, UiaRaiseStructureChangedEvent, UiaRect, UiaReturnRawElementProvider,
    UiaRootObjectId, UIA_E_ELEMENTNOTAVAILABLE, UIA_E_ELEMENTNOTENABLED, UIA_PATTERN_ID,
    UIA_PROPERTY_ID,
};

/// The accessible name of the strip.
const BAR_NAME: &str = "Menu bar";
/// The accessible name of "…".
const MORE_NAME: &str = "More";

/// The strip window `hwnd` of a session: plain data, so any thread may
/// hold it; each call reads the strip on the UI thread ([`on_ui`]).
#[derive(Clone, Copy)]
struct StripRef {
    hwnd: isize,
    session: SessionRef,
}

/// One title, read on the UI thread.
struct Element {
    slot: Slot,
    name: String,
    /// Its rectangle on the screen, pixels.
    rect: (i32, i32, i32, i32),
}

/// What the strip reports, read on the UI thread.
struct Snapshot {
    window: WindowId,
    generation: u32,
    elements: Vec<Element>,
    /// The title the keyboard is on, in bar mode.
    focused: Option<usize>,
    /// The title whose menu is open.
    open: Option<usize>,
}

fn gone() -> windows::core::Error {
    windows::core::HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32).into()
}

fn options() -> ProviderOptions {
    ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading
}

fn none<T>() -> Result<T> {
    Err(windows::core::Error::empty())
}

/// Read strip window `hwnd`, on the UI thread.
fn snapshot(shared: &Shared, hwnd: HWND) -> Option<Snapshot> {
    let window = {
        let st = shared.state.try_borrow().ok()?;
        st.shell
            .windows
            .iter()
            .find(|(_, w)| w.strip.as_ref().is_some_and(|s| s.hwnd == hwnd))
            .map(|(id, _)| WindowId(*id))?
    };
    let titles = bar::titles(shared, window);
    let (generation, keyed, open) = bar::uia_state(shared, window)?;
    let elements: Vec<Element> = titles
        .into_iter()
        .zip(bar::slots(shared, window))
        .map(|((title, a), slot)| Element {
            slot,
            name: if slot == Slot::More {
                MORE_NAME.to_owned()
            } else {
                title
            },
            rect: (a.x, a.y, a.w, a.h),
        })
        .collect();
    let at = |slot: Option<Slot>| slot.and_then(|s| elements.iter().position(|e| e.slot == s));
    Some(Snapshot {
        window,
        generation,
        focused: at(keyed),
        open: at(open),
        elements,
    })
}

impl StripRef {
    fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut _)
    }

    fn read(&self) -> Result<Snapshot> {
        let hwnd = self.hwnd;
        on_ui(self.session, self.hwnd(), move |shared| {
            snapshot(shared, HWND(hwnd as *mut _))
        })
        .flatten()
        .ok_or_else(gone)
    }

    fn root(&self) -> Root {
        Root { strip: *self }
    }

    fn element(&self, s: &Snapshot, index: usize) -> Item {
        Item {
            strip: *self,
            index,
            generation: s.generation,
        }
    }

    /// Expand or collapse the title at `index` of layout `generation`, on
    /// the UI thread, as a press does.
    fn act(&self, index: usize, generation: u32, expand: bool) -> Result<()> {
        let hwnd = self.hwnd;
        on_ui(self.session, self.hwnd(), move |shared| {
            let s = snapshot(shared, HWND(hwnd as *mut _)).ok_or_else(gone)?;
            if s.generation != generation {
                return Err(gone());
            }
            let e = s.elements.get(index).ok_or_else(gone)?;
            if super::command_bar::blocked(shared, s.window) {
                return Err(windows::core::HRESULT(UIA_E_ELEMENTNOTENABLED as i32).into());
            }
            if expand {
                bar::expand(shared, s.window, e.slot);
            } else {
                bar::collapse(shared, s.window, e.slot);
            }
            Ok(())
        })
        .ok_or_else(gone)?
    }
}

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IRawElementProviderFragmentRoot,
    Agile = false
)]
struct Root {
    strip: StripRef,
}

impl IRawElementProviderSimple_Impl for Root_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(options())
    }

    fn GetPatternProvider(&self, _pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        none()
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        Ok(match property {
            p if p == UIA_ControlTypePropertyId => VARIANT::from(UIA_MenuBarControlTypeId.0),
            p if p == UIA_NamePropertyId => text(BAR_NAME),
            p if p == UIA_IsControlElementPropertyId || p == UIA_IsContentElementPropertyId => {
                VARIANT::from(true)
            }
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        // SAFETY: the window is live while UIA queries its provider.
        unsafe { UiaHostProviderFromHwnd(self.strip.hwnd()) }
    }
}

impl IRawElementProviderFragment_Impl for Root_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let s = self.strip.read()?;
        if s.elements.is_empty() {
            return none();
        }
        match direction {
            d if d == NavigateDirection_FirstChild => Ok(self.strip.element(&s, 0).into()),
            d if d == NavigateDirection_LastChild => {
                Ok(self.strip.element(&s, s.elements.len() - 1).into())
            }
            _ => none(),
        }
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        Ok(UiaRect::default())
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        Err(E_FAIL.into()) // the strip never takes the focus
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(self.to_interface())
    }
}

impl IRawElementProviderFragmentRoot_Impl for Root_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        let s = self.strip.read()?;
        let at = s.elements.iter().position(|e| {
            let (l, t, w, h) = e.rect;
            x >= l as f64 && x < (l + w) as f64 && y >= t as f64 && y < (t + h) as f64
        });
        match at {
            Some(index) => Ok(self.strip.element(&s, index).into()),
            None => Ok(self.to_interface()),
        }
    }

    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        let s = self.strip.read()?;
        match s.focused {
            Some(index) => Ok(self.strip.element(&s, index).into()),
            None => none(),
        }
    }
}

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IExpandCollapseProvider,
    Agile = false
)]
struct Item {
    strip: StripRef,
    index: usize,
    generation: u32,
}

impl Item {
    fn read(&self) -> Result<Snapshot> {
        let s = self.strip.read()?;
        if s.generation != self.generation || self.index >= s.elements.len() {
            return Err(gone());
        }
        Ok(s)
    }
}

impl IRawElementProviderSimple_Impl for Item_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(options())
    }

    fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        self.read()?;
        if pattern == UIA_ExpandCollapsePatternId {
            let p: IExpandCollapseProvider = self.to_interface();
            p.cast()
        } else {
            none()
        }
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let s = self.read()?;
        let e = &s.elements[self.index];
        Ok(match property {
            p if p == UIA_ControlTypePropertyId => VARIANT::from(UIA_MenuItemControlTypeId.0),
            p if p == UIA_NamePropertyId => text(&e.name),
            p if p == UIA_AccessKeyPropertyId => match e.slot {
                Slot::Title(_) => match e.name.chars().next() {
                    Some(c) => text(&format!("Alt+{}", c.to_uppercase())),
                    None => VARIANT::default(),
                },
                Slot::More => VARIANT::default(),
            },
            p if p == UIA_IsEnabledPropertyId => VARIANT::from(true),
            p if p == UIA_IsKeyboardFocusablePropertyId => VARIANT::from(true),
            p if p == UIA_HasKeyboardFocusPropertyId => {
                VARIANT::from(s.focused == Some(self.index) && s.open.is_none())
            }
            p if p == UIA_IsControlElementPropertyId || p == UIA_IsContentElementPropertyId => {
                VARIANT::from(true)
            }
            p if p == UIA_ExpandCollapseExpandCollapseStatePropertyId => {
                VARIANT::from(expand_state(s.open == Some(self.index)).0)
            }
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        none()
    }
}

impl IRawElementProviderFragment_Impl for Item_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let s = self.read()?;
        let to = match direction {
            d if d == NavigateDirection_Parent => return Ok(self.strip.root().into()),
            d if d == NavigateDirection_NextSibling => Some(self.index + 1),
            d if d == NavigateDirection_PreviousSibling => self.index.checked_sub(1),
            _ => None,
        };
        match to.filter(|to| *to < s.elements.len()) {
            Some(to) => Ok(self.strip.element(&s, to).into()),
            None => none(),
        }
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        let id = [
            UiaAppendRuntimeId as i32,
            (self.generation & 0x7fff_ffff) as i32,
            self.index as i32 + 1,
        ];
        // SAFETY: an array of i32, filled from live values; the caller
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
        let s = self.read()?;
        let (l, t, w, h) = s.elements[self.index].rect;
        Ok(UiaRect {
            left: l as f64,
            top: t as f64,
            width: w as f64,
            height: h as f64,
        })
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        Err(E_FAIL.into()) // the strip never takes the focus
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(self.strip.root().into())
    }
}

impl IExpandCollapseProvider_Impl for Item_Impl {
    fn Expand(&self) -> Result<()> {
        self.strip.act(self.index, self.generation, true)
    }

    fn Collapse(&self) -> Result<()> {
        self.strip.act(self.index, self.generation, false)
    }

    fn ExpandCollapseState(&self) -> Result<ExpandCollapseState> {
        let s = self.read()?;
        Ok(expand_state(s.open == Some(self.index)))
    }
}

fn expand_state(open: bool) -> ExpandCollapseState {
    if open {
        ExpandCollapseState_Expanded
    } else {
        ExpandCollapseState_Collapsed
    }
}

fn strip_ref(shared: &Rc<Shared>, hwnd: HWND) -> StripRef {
    StripRef {
        hwnd: hwnd.0 as isize,
        session: session_ref(shared),
    }
}

/// Answer `WM_GETOBJECT` for a strip: its provider for UIA's root-object
/// request, `None` for another object.
pub(super) fn get_object(
    shared: &Rc<Shared>,
    hwnd: HWND,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    if lparam.0 as i32 != UiaRootObjectId {
        return None;
    }
    let provider: IRawElementProviderSimple = strip_ref(shared, hwnd).root().into();
    // SAFETY: the documented reply to WM_GETOBJECT for UiaRootObjectId.
    Some(unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, &provider) })
}

fn listening() -> bool {
    // SAFETY: plain query.
    unsafe { UiaClientsAreListening() }.as_bool()
}

// The events raised, for this crate's tests: the element's name (the
// strip's for menu mode) and what was raised ("MenuModeStart",
// "MenuModeEnd", "Focus").
#[cfg(test)]
thread_local! {
    static RAISED: std::cell::RefCell<Vec<(String, &'static str)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// For this crate's tests: take the events raised so far.
#[cfg(test)]
pub(super) fn take_raised() -> Vec<(String, &'static str)> {
    RAISED.with(|r| std::mem::take(&mut *r.borrow_mut()))
}

#[cfg(test)]
fn record(name: &str, what: &'static str) {
    RAISED.with(|r| r.borrow_mut().push((name.to_owned(), what)));
}

#[cfg(not(test))]
fn record(_: &str, _: &'static str) {}

/// A menu of the strip closed with the focus back on the content (for the
/// tests: the focus event is the drawn menu's, `drawn_menu_uia`).
pub(super) fn content_focused() {
    record("content", "Focus");
}

/// The strip's titles or their places changed.
pub(super) fn structure_changed(shared: &Rc<Shared>, window: WindowId) {
    if !listening() {
        return;
    }
    let Some(hwnd) = bar::strip(shared, window) else {
        return;
    };
    let root: IRawElementProviderSimple = strip_ref(shared, hwnd).root().into();
    // SAFETY: a provider of this thread; for ChildrenInvalidated the
    // runtime id is the parent's own (an empty array).
    let _ = unsafe {
        UiaRaiseStructureChangedEvent(
            &root,
            StructureChangeType_ChildrenInvalidated,
            std::ptr::null_mut(),
            0,
        )
    };
}

/// Bar mode, or a menu of the strip, began (`on`) or ended.
pub(super) fn menu_mode(shared: &Rc<Shared>, window: WindowId, on: bool) {
    record(BAR_NAME, if on { "MenuModeStart" } else { "MenuModeEnd" });
    if !listening() {
        return;
    }
    let Some(hwnd) = bar::strip(shared, window) else {
        return;
    };
    let root: IRawElementProviderSimple = strip_ref(shared, hwnd).root().into();
    let event = if on {
        UIA_MenuModeStartEventId
    } else {
        UIA_MenuModeEndEventId
    };
    // SAFETY: a provider of this thread.
    let _ = unsafe { UiaRaiseAutomationEvent(&root, event) };
    if on {
        focus_changed(shared, window);
    }
}

/// The keyboard moved to another title in bar mode.
pub(super) fn focus_changed(shared: &Rc<Shared>, window: WindowId) {
    let Some(hwnd) = bar::strip(shared, window) else {
        return;
    };
    let Some(s) = snapshot(shared, hwnd) else {
        return;
    };
    let Some(at) = s.focused else {
        return;
    };
    record(&s.elements[at].name, "Focus");
    if listening() {
        let item: IRawElementProviderSimple = strip_ref(shared, hwnd).element(&s, at).into();
        // SAFETY: a provider of this thread.
        let _ = unsafe { UiaRaiseAutomationEvent(&item, UIA_AutomationFocusChangedEventId) };
    }
}

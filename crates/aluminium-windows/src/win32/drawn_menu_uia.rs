//! UI Automation for the menus the backend draws (`drawn_menu.rs`), as a
//! system menu appears.
//!
//! * Each popup is a fragment root with the Menu control type, named for
//!   the menu when it has a title.
//! * Each row is a virtual MenuItem with its name, its shortcut
//!   (AcceleratorKey), its place among the items (PositionInSet), and
//!   whether it is enabled. An item has the Invoke pattern, or the Toggle
//!   pattern when it has a checked state; a row with a submenu has the
//!   ExpandCollapse pattern. A separator is a Separator.
//! * The popup never has the focus (it stays in the window the menu was
//!   opened from), so the highlighted item says that it has the keyboard
//!   focus, and its highlighting raises a focus event, as a system menu's
//!   does. MenuOpened and MenuClosed come from each popup.
//!
//! An element answers only while its popup is up: a popup shows one menu,
//! once (its number is part of each element's identity). What a client asks
//! for is posted to the popup and runs from the app's loop, through the same
//! code as the keyboard's, never inside the client's call.

use std::rc::Rc;
use std::sync::OnceLock;

use super::drawn_menu::{read, Act, Element, Reading};
use super::state::Shared;
use super::ui_thread::{on_ui, session_ref, SessionRef};
use super::util::text_variant as text;
use crate::drawn_menu_logic::RowKind;

use windows::core::{implement, w, IUnknown, IUnknownImpl, Interface, Result, HRESULT};
use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Variant::{VARIANT, VT_I4};
use windows::Win32::UI::Accessibility::{
    ExpandCollapseState, ExpandCollapseState_Collapsed, ExpandCollapseState_Expanded,
    IExpandCollapseProvider, IExpandCollapseProvider_Impl, IInvokeProvider, IInvokeProvider_Impl,
    IRawElementProviderFragment, IRawElementProviderFragmentRoot,
    IRawElementProviderFragmentRoot_Impl, IRawElementProviderFragment_Impl,
    IRawElementProviderSimple, IRawElementProviderSimple_Impl, IToggleProvider,
    IToggleProvider_Impl, NavigateDirection, NavigateDirection_FirstChild,
    NavigateDirection_LastChild, NavigateDirection_NextSibling, NavigateDirection_Parent,
    NavigateDirection_PreviousSibling, NotifyWinEvent, ProviderOptions,
    ProviderOptions_ServerSideProvider, ProviderOptions_UseComThreading, ToggleState,
    ToggleState_Off, ToggleState_On, UIA_AcceleratorKeyPropertyId,
    UIA_AutomationFocusChangedEventId, UIA_ControlTypePropertyId,
    UIA_ExpandCollapseExpandCollapseStatePropertyId, UIA_ExpandCollapsePatternId,
    UIA_HasKeyboardFocusPropertyId, UIA_InvokePatternId, UIA_IsContentElementPropertyId,
    UIA_IsControlElementPropertyId, UIA_IsEnabledPropertyId, UIA_IsKeyboardFocusablePropertyId,
    UIA_IsOffscreenPropertyId, UIA_MenuClosedEventId, UIA_MenuControlTypeId,
    UIA_MenuItemControlTypeId, UIA_MenuOpenedEventId, UIA_NamePropertyId,
    UIA_PositionInSetPropertyId, UIA_SeparatorControlTypeId, UIA_SizeOfSetPropertyId,
    UIA_TogglePatternId, UIA_ToggleToggleStatePropertyId, UiaAppendRuntimeId,
    UiaClientsAreListening, UiaHostProviderFromHwnd, UiaRaiseAutomationEvent, UiaRect,
    UiaReturnRawElementProvider, UiaRootObjectId, UIA_EVENT_ID, UIA_E_ELEMENTNOTAVAILABLE,
    UIA_E_ELEMENTNOTENABLED, UIA_PATTERN_ID, UIA_PROPERTY_ID,
};
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    PostMessageW, RegisterWindowMessageW, CHILDID_SELF, EVENT_OBJECT_FOCUS, OBJID_CLIENT, WM_NULL,
};

/// The popup `hwnd` of a session: plain data, so any thread may hold it;
/// each call reads the menu on the UI thread.
#[derive(Clone, Copy)]
struct PopupRef {
    hwnd: isize,
    session: SessionRef,
}

fn gone() -> windows::core::Error {
    HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32).into()
}

/// No element, pattern or value: a null answer with `S_OK`.
fn none<T>() -> Result<T> {
    Err(windows::core::Error::empty())
}

fn options() -> ProviderOptions {
    ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading
}

/// The message that carries a client's [`Act`], packed in its `wparam`.
pub(super) fn act_message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| {
        // SAFETY: a static NUL-terminated name.
        match unsafe { RegisterWindowMessageW(w!("Aluminium.DrawnMenuAct")) } {
            0 => WM_NULL,
            id => id,
        }
    })
}

impl PopupRef {
    fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut _)
    }

    fn read(&self) -> Result<Reading> {
        let hwnd = self.hwnd;
        on_ui(self.session, self.hwnd(), move |shared| {
            read(shared, HWND(hwnd as *mut _))
        })
        .flatten()
        .ok_or_else(gone)
    }

    fn root(&self) -> Root {
        Root { popup: *self }
    }

    fn row(&self, reading: &Reading, index: usize) -> Row {
        Row {
            popup: *self,
            index,
            number: reading.number,
        }
    }
}

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IRawElementProviderFragmentRoot,
    Agile = false
)]
struct Root {
    popup: PopupRef,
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
            p if p == UIA_ControlTypePropertyId => VARIANT::from(UIA_MenuControlTypeId.0),
            p if p == UIA_NamePropertyId => text(&self.popup.read()?.name),
            p if p == UIA_IsControlElementPropertyId => VARIANT::from(true),
            // As a system menu: its items are the content.
            p if p == UIA_IsContentElementPropertyId => VARIANT::from(false),
            p if p == UIA_IsKeyboardFocusablePropertyId => VARIANT::from(false),
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        // SAFETY: the window is live while UIA queries its provider.
        unsafe { UiaHostProviderFromHwnd(self.popup.hwnd()) }
    }
}

impl IRawElementProviderFragment_Impl for Root_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        // The window's host provider knows its parent and siblings.
        let r = self.popup.read()?;
        let to = match direction {
            d if d == NavigateDirection_FirstChild => Some(0),
            d if d == NavigateDirection_LastChild => r.elements.len().checked_sub(1),
            _ => None,
        };
        match to.filter(|to| *to < r.elements.len()) {
            Some(to) => Ok(self.popup.row(&r, to).into()),
            None => none(),
        }
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut()) // the host provider's
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        Ok(UiaRect::default()) // the host provider's
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        Err(E_FAIL.into()) // a menu's popup never takes it
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(self.to_interface())
    }
}

impl IRawElementProviderFragmentRoot_Impl for Root_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        let r = self.popup.read()?;
        let at = r.elements.iter().position(|e| {
            let a = e.area;
            !e.hidden
                && x >= a.x as f64
                && x < a.right() as f64
                && y >= a.y as f64
                && y < a.bottom() as f64
        });
        match at {
            Some(index) => Ok(self.popup.row(&r, index).into()),
            None => Ok(self.to_interface()),
        }
    }

    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        let r = self.popup.read()?;
        match r.focused {
            Some(index) => Ok(self.popup.row(&r, index).into()),
            None => none(),
        }
    }
}

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IInvokeProvider,
    IToggleProvider,
    IExpandCollapseProvider,
    Agile = false
)]
struct Row {
    popup: PopupRef,
    index: usize,
    /// The popup this element was made for; a window handle may be used
    /// again.
    number: u32,
}

/// Which pattern an element has: exactly one, or none for a separator.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pattern {
    Invoke,
    Toggle(bool),
    Expand(bool),
    None,
}

fn pattern_of(e: &Element) -> Pattern {
    match (e.kind, e.checked) {
        (RowKind::Separator, _) => Pattern::None,
        (RowKind::Submenu, _) => Pattern::Expand(e.expanded),
        (RowKind::Item { .. }, Some(on)) => Pattern::Toggle(on),
        (RowKind::Item { .. }, None) => Pattern::Invoke,
    }
}

fn enabled(e: &Element) -> bool {
    !matches!(e.kind, RowKind::Item { enabled: false })
}

impl Row {
    fn read(&self) -> Result<Reading> {
        let r = self.popup.read()?;
        if r.number != self.number || self.index >= r.elements.len() {
            return Err(gone());
        }
        Ok(r)
    }

    /// Ask the popup for `act` on this row.
    fn act(&self, act: Act) -> Result<()> {
        let r = self.read()?;
        let e = &r.elements[self.index];
        if e.kind == RowKind::Separator || !enabled(e) {
            return Err(HRESULT(UIA_E_ELEMENTNOTENABLED as i32).into());
        }
        // SAFETY: posting plain data; a window that went refuses it.
        unsafe {
            PostMessageW(
                Some(self.popup.hwnd()),
                act_message(),
                WPARAM(act.packed(self.index)),
                LPARAM(0),
            )
        }
    }
}

impl IRawElementProviderSimple_Impl for Row_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(options())
    }

    fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        let r = self.read()?;
        match pattern_of(&r.elements[self.index]) {
            Pattern::Invoke if pattern == UIA_InvokePatternId => {
                let p: IInvokeProvider = self.to_interface();
                p.cast()
            }
            Pattern::Toggle(_) if pattern == UIA_TogglePatternId => {
                let p: IToggleProvider = self.to_interface();
                p.cast()
            }
            Pattern::Expand(_) if pattern == UIA_ExpandCollapsePatternId => {
                let p: IExpandCollapseProvider = self.to_interface();
                p.cast()
            }
            _ => none(),
        }
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let r = self.read()?;
        let e = &r.elements[self.index];
        let separator = e.kind == RowKind::Separator;
        let is_item = |e: &&Element| e.kind != RowKind::Separator;
        Ok(match property {
            p if p == UIA_ControlTypePropertyId => VARIANT::from(if separator {
                UIA_SeparatorControlTypeId.0
            } else {
                UIA_MenuItemControlTypeId.0
            }),
            p if p == UIA_NamePropertyId => text(&e.name),
            p if p == UIA_AcceleratorKeyPropertyId => match &e.shortcut {
                Some(shortcut) => text(shortcut),
                None => VARIANT::default(),
            },
            p if p == UIA_IsEnabledPropertyId => VARIANT::from(enabled(e)),
            p if p == UIA_IsKeyboardFocusablePropertyId => VARIANT::from(!separator && enabled(e)),
            p if p == UIA_HasKeyboardFocusPropertyId => {
                VARIANT::from(r.focused == Some(self.index))
            }
            p if p == UIA_IsOffscreenPropertyId => VARIANT::from(e.hidden),
            p if p == UIA_IsControlElementPropertyId => VARIANT::from(true),
            p if p == UIA_IsContentElementPropertyId => VARIANT::from(!separator),
            p if p == UIA_PositionInSetPropertyId && !separator => {
                let before = r.elements[..self.index].iter().filter(is_item).count();
                VARIANT::from(before as i32 + 1)
            }
            p if p == UIA_SizeOfSetPropertyId && !separator => {
                VARIANT::from(r.elements.iter().filter(is_item).count() as i32)
            }
            p if p == UIA_ToggleToggleStatePropertyId => match pattern_of(e) {
                Pattern::Toggle(on) => VARIANT::from(toggle_state(on).0),
                _ => VARIANT::default(),
            },
            p if p == UIA_ExpandCollapseExpandCollapseStatePropertyId => match pattern_of(e) {
                Pattern::Expand(open) => VARIANT::from(expand_state(open).0),
                _ => VARIANT::default(),
            },
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        none() // not a window of its own
    }
}

impl IRawElementProviderFragment_Impl for Row_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let r = self.read()?;
        let to = match direction {
            d if d == NavigateDirection_Parent => return Ok(self.popup.root().into()),
            d if d == NavigateDirection_NextSibling => Some(self.index + 1),
            d if d == NavigateDirection_PreviousSibling => self.index.checked_sub(1),
            _ => None,
        };
        match to.filter(|to| *to < r.elements.len()) {
            Some(to) => Ok(self.popup.row(&r, to).into()),
            None => none(),
        }
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        let id = [
            UiaAppendRuntimeId as i32,
            (self.number & 0x7fff_ffff) as i32,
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
        let area = self.read()?.elements[self.index].area;
        Ok(UiaRect {
            left: area.x as f64,
            top: area.y as f64,
            width: area.w as f64,
            height: area.h as f64,
        })
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        self.act(Act::Highlight)
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(self.popup.root().into())
    }
}

impl IInvokeProvider_Impl for Row_Impl {
    fn Invoke(&self) -> Result<()> {
        self.act(Act::Press)
    }
}

impl IToggleProvider_Impl for Row_Impl {
    fn Toggle(&self) -> Result<()> {
        // The app owns the state: toggling is the command, as a click is.
        self.act(Act::Press)
    }

    fn ToggleState(&self) -> Result<ToggleState> {
        match pattern_of(&self.read()?.elements[self.index]) {
            Pattern::Toggle(on) => Ok(toggle_state(on)),
            _ => Err(gone()),
        }
    }
}

impl IExpandCollapseProvider_Impl for Row_Impl {
    fn Expand(&self) -> Result<()> {
        self.act(Act::Expand)
    }

    fn Collapse(&self) -> Result<()> {
        self.act(Act::Collapse)
    }

    fn ExpandCollapseState(&self) -> Result<ExpandCollapseState> {
        Ok(expand_state(self.read()?.elements[self.index].expanded))
    }
}

fn toggle_state(on: bool) -> ToggleState {
    if on {
        ToggleState_On
    } else {
        ToggleState_Off
    }
}

fn expand_state(open: bool) -> ExpandCollapseState {
    if open {
        ExpandCollapseState_Expanded
    } else {
        ExpandCollapseState_Collapsed
    }
}

fn popup_ref(shared: &Rc<Shared>, hwnd: HWND) -> PopupRef {
    PopupRef {
        hwnd: hwnd.0 as isize,
        session: session_ref(shared),
    }
}

/// Answer `WM_GETOBJECT` for a popup: its provider for UIA's root-object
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
    let provider: IRawElementProviderSimple = popup_ref(shared, hwnd).root().into();
    // SAFETY: the documented reply to WM_GETOBJECT for UiaRootObjectId.
    Some(unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, &provider) })
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

// The events raised, for this crate's tests: the item's name (or the
// menu's) and what was raised. Recorded whether or not a client listens.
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

fn listening() -> bool {
    // SAFETY: plain query.
    unsafe { UiaClientsAreListening() }.as_bool()
}

fn raise(provider: &IRawElementProviderSimple, event: UIA_EVENT_ID) {
    if listening() {
        // SAFETY: a provider of this thread.
        let _ = unsafe { UiaRaiseAutomationEvent(provider, event) };
    }
}

fn raise_menu(shared: &Rc<Shared>, hwnd: HWND, what: &'static str, event: UIA_EVENT_ID) {
    if !cfg!(test) && !listening() {
        return;
    }
    if let Some(r) = read(shared, hwnd) {
        record(&r.name, what);
    } else {
        record("", what);
    }
    raise(&popup_ref(shared, hwnd).root().into(), event);
}

/// A popup is on the screen.
pub(super) fn opened(shared: &Rc<Shared>, hwnd: HWND) {
    raise_menu(shared, hwnd, "MenuOpened", UIA_MenuOpenedEventId);
}

/// A popup is about to go; its menu may have ended already.
pub(super) fn closed(shared: &Rc<Shared>, hwnd: HWND) {
    raise_menu(shared, hwnd, "MenuClosed", UIA_MenuClosedEventId);
}

/// The highlight of a popup moved to an item: what a screen reader reads.
pub(super) fn highlighted(shared: &Rc<Shared>, hwnd: HWND) {
    if !cfg!(test) && !listening() {
        return;
    }
    let Some(r) = read(shared, hwnd) else {
        return;
    };
    // A parent's row stays highlighted under its open submenu, but the
    // keyboard is not there.
    let Some(index) = r.focused else {
        return;
    };
    record(&r.elements[index].name, "Focus");
    let row = popup_ref(shared, hwnd).row(&r, index);
    raise(&row.into(), UIA_AutomationFocusChangedEventId);
}

/// The menu is gone: what had the focus all along has it for a screen
/// reader too.
pub(super) fn focus_returned() {
    // SAFETY: plain query, and an event about a live window of this thread.
    unsafe {
        let focus = GetFocus();
        if !focus.is_invalid() {
            NotifyWinEvent(
                EVENT_OBJECT_FOCUS,
                focus,
                OBJID_CLIENT.0,
                CHILDID_SELF as i32,
            );
        }
    }
}

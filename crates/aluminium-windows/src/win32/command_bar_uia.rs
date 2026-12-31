//! UI Automation for the command bar (`command_bar.rs`), as WinUI's
//! `CommandBar` appears: a ToolBar whose children are its commands.
//!
//! * The bar window is a fragment root with the ToolBar control type.
//! * Each item on the bar is a virtual Button: with the Invoke pattern, or
//!   the Toggle pattern for an item with a checked state. Its name is its
//!   title (the tooltip when it has none), its help text the tooltip, and
//!   it is disabled, focused and placed as the bar shows it. A separator
//!   is a Separator.
//! * A search field collapsed to its button is a Button that opens it. An
//!   open search field is its own `EDIT`, named for the item: a window
//!   just after the bar's (UI Automation lists a window's child windows
//!   before its virtual children, so it is not the bar's child).
//! * Focus goes only where the keyboard goes (not to a disabled item or a
//!   separator), and nothing is invoked or focused behind a modal
//!   surface. Events say what changed: IsEnabled, ToggleState, the
//!   overflow's ExpandCollapseState, and focus moves within the bar.
//! * "…" is a Button named "See more" with the ExpandCollapse pattern:
//!   expanded while its menu is open. The menu is the system's.
//!
//! An element made for one layout of the bar answers only while the bar
//! keeps it (`CommandBar::generation`): a client holding one does not
//! reach another item at the same place. Invoking goes through the bar's
//! own handling, as a click does, posted to it from the UI thread.

use std::rc::Rc;

use aluminium_core::protocol::{ToolbarItemId, ToolbarItemKind, WindowId};

use super::command_bar::{blocked, slot_blocked, window_of_bar, CommandBar, OVERFLOW_NAME};
use super::state::Shared;
use super::ui_thread::{on_ui, session_ref, SessionRef};
use super::util::text_variant as text;
use crate::command_bar_logic::Slot;

use windows::core::{implement, IUnknown, IUnknownImpl, Interface, Result};
use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::Graphics::Gdi::InvalidateRect;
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
    NavigateDirection_PreviousSibling, ProviderOptions, ProviderOptions_ServerSideProvider,
    ProviderOptions_UseComThreading, StructureChangeType_ChildrenInvalidated, ToggleState,
    ToggleState_Off, ToggleState_On, UIA_AutomationFocusChangedEventId, UIA_ButtonControlTypeId,
    UIA_ControlTypePropertyId, UIA_ExpandCollapseExpandCollapseStatePropertyId,
    UIA_ExpandCollapsePatternId, UIA_HasKeyboardFocusPropertyId, UIA_HelpTextPropertyId,
    UIA_InvokePatternId, UIA_IsContentElementPropertyId, UIA_IsControlElementPropertyId,
    UIA_IsEnabledPropertyId, UIA_IsKeyboardFocusablePropertyId, UIA_NamePropertyId,
    UIA_SeparatorControlTypeId, UIA_TogglePatternId, UIA_ToggleToggleStatePropertyId,
    UIA_ToolBarControlTypeId, UiaAppendRuntimeId, UiaClientsAreListening, UiaHostProviderFromHwnd,
    UiaRaiseAutomationEvent, UiaRaiseAutomationPropertyChangedEvent, UiaRaiseStructureChangedEvent,
    UiaRect, UiaReturnRawElementProvider, UiaRootObjectId, UIA_E_ELEMENTNOTAVAILABLE,
    UIA_E_ELEMENTNOTENABLED, UIA_PATTERN_ID, UIA_PROPERTY_ID,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{EndMenu, PostMessageW};

/// The accessible name of the bar.
const BAR_NAME: &str = "Toolbar";

/// The bar window `hwnd` of a session: plain data, so any thread may hold
/// it; each call reads the bar on the UI thread ([`on_ui`]).
#[derive(Clone, Copy)]
struct BarRef {
    hwnd: isize,
    session: SessionRef,
}

/// What one element on the bar is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Role {
    Button,
    Toggle(bool),
    Separator,
    /// A collapsed search field's button.
    Search,
    Overflow,
}

/// One element on the bar, read on the UI thread.
struct Element {
    slot: Slot,
    role: Role,
    name: String,
    help: String,
    enabled: bool,
    /// Its rectangle on the screen, pixels.
    rect: (i32, i32, i32, i32),
}

/// What the bar reports, read on the UI thread.
struct Snapshot {
    generation: u32,
    elements: Vec<Element>,
    /// The element the keyboard is on, while the bar has the focus.
    focused: Option<usize>,
    overflow_open: bool,
}

fn gone() -> windows::core::Error {
    windows::core::HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32).into()
}

fn options() -> ProviderOptions {
    ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading
}

/// No element, pattern or value: a null answer with `S_OK`.
fn none<T>() -> Result<T> {
    Err(windows::core::Error::empty())
}

/// Read the bar `bar` (its window `hwnd`) at `dpi`, on the UI thread.
fn snapshot(bar: &CommandBar, dpi: u32) -> Snapshot {
    let mut origin = POINT::default();
    // SAFETY: plain coordinate conversion on a live window.
    unsafe {
        let _ = ClientToScreen(bar.hwnd, &mut origin);
    }
    let mut elements = Vec::new();
    for placed in &bar.layout.placed {
        let item = placed.slot.item().and_then(|i| bar.items.get(i));
        let role = match (placed.slot, item.map(|i| &i.kind)) {
            (Slot::Overflow, _) => Role::Overflow,
            (
                Slot::Search {
                    collapsed: true, ..
                },
                _,
            ) => Role::Search,
            (Slot::Search { .. }, _) => continue,
            (_, Some(ToolbarItemKind::Separator)) => Role::Separator,
            (_, Some(ToolbarItemKind::Button)) => match item.and_then(|i| i.checked) {
                Some(on) => Role::Toggle(on),
                None => Role::Button,
            },
            _ => continue,
        };
        let (name, help) = match (role, item) {
            (Role::Overflow, _) => (OVERFLOW_NAME.to_owned(), String::new()),
            (_, Some(item)) => {
                let help = item.tooltip.clone();
                let name = if !item.title.is_empty() {
                    item.title.clone()
                } else if let ToolbarItemKind::Search { placeholder } = &item.kind {
                    placeholder.clone()
                } else {
                    help.clone()
                };
                (name, help)
            }
            _ => (String::new(), String::new()),
        };
        let r = bar.slot_rect(placed.slot, dpi).unwrap_or_default();
        elements.push(Element {
            slot: placed.slot,
            role,
            name,
            help,
            enabled: item.is_none_or(|i| i.enabled),
            rect: (
                origin.x + r.left,
                origin.y + r.top,
                r.right - r.left,
                r.bottom - r.top,
            ),
        });
    }
    // SAFETY: plain query, on the UI thread (whose focus it is).
    let has_focus = unsafe { GetFocus() } == bar.hwnd;
    let focused = bar
        .focus
        .filter(|_| has_focus)
        .and_then(|f| elements.iter().position(|e| e.slot == f));
    Snapshot {
        generation: bar.generation,
        elements,
        focused,
        overflow_open: bar.overflow_open,
    }
}

/// Run `work` on bar window `hwnd`'s bar, on the UI thread.
fn with_bar<T>(shared: &Shared, hwnd: HWND, work: impl FnOnce(&CommandBar, u32) -> T) -> Option<T> {
    let st = shared.state.try_borrow().ok()?;
    let (window, _) = window_of_bar(&st, hwnd)?;
    let w = st.shell.windows.get(&window.0)?;
    w.bar.as_ref().map(|bar| work(bar, w.dpi))
}

impl BarRef {
    fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut _)
    }

    fn read(&self) -> Result<Snapshot> {
        let hwnd = self.hwnd;
        on_ui(self.session, self.hwnd(), move |shared| {
            with_bar(shared, HWND(hwnd as *mut _), snapshot)
        })
        .flatten()
        .ok_or_else(gone)
    }

    fn root(&self) -> Root {
        Root { bar: *self }
    }

    fn element(&self, s: &Snapshot, index: usize) -> Item {
        Item {
            bar: *self,
            index,
            generation: s.generation,
        }
    }

    /// Activate the element at `index` of layout `generation` on the UI
    /// thread, as a click does; `expand` (for "…") says which way.
    fn act(&self, index: usize, generation: u32, act: Act) -> Result<()> {
        let hwnd = self.hwnd;
        on_ui(self.session, self.hwnd(), move |shared| {
            let hwnd = HWND(hwnd as *mut _);
            let found = with_bar(shared, hwnd, |bar, dpi| {
                let s = snapshot(bar, dpi);
                if s.generation != generation {
                    return None;
                }
                s.elements
                    .get(index)
                    .map(|e| (e.slot, e.enabled, s.overflow_open))
            })
            .flatten();
            let Some((slot, enabled, open)) = found else {
                return Err(gone());
            };
            // Behind a modal surface the bar takes nothing, as a click; with
            // the state borrowed it cannot tell, and takes nothing either.
            let behind_modal =
                with_bar_window_of(shared, hwnd, |window| slot_blocked(shared, window, slot))
                    .unwrap_or(true);
            if !enabled || behind_modal {
                return Err(windows::core::HRESULT(UIA_E_ELEMENTNOTENABLED as i32).into());
            }
            match act {
                Act::Collapse => {
                    if open {
                        super::drawn_menu::dismiss(shared);
                        // SAFETY: ends this thread's menu loop.
                        unsafe {
                            let _ = EndMenu();
                        }
                    }
                }
                Act::Expand if open => {}
                Act::Invoke | Act::Expand => {
                    // From the bar's own handling, as a click does.
                    let placed = with_bar(shared, hwnd, |bar, _| {
                        bar.layout.placed.iter().position(|p| p.slot == slot)
                    })
                    .flatten()
                    .ok_or_else(gone)?;
                    // SAFETY: posting to a live window.
                    unsafe {
                        PostMessageW(
                            Some(hwnd),
                            invoke_message(),
                            WPARAM(placed),
                            LPARAM(generation as isize),
                        )?;
                    }
                }
            }
            Ok(())
        })
        .ok_or_else(gone)?
    }

    /// Give the bar the keyboard focus, on the element at `index` of
    /// layout `generation` if one is named. A disabled element, a
    /// separator, and anything behind a modal surface refuse it, as they
    /// refuse the keyboard.
    fn focus(&self, index: Option<(usize, u32)>) -> Result<()> {
        let hwnd = self.hwnd;
        on_ui(self.session, self.hwnd(), move |shared| {
            let hwnd = HWND(hwnd as *mut _);
            let Some(window) = with_bar_window_of(shared, hwnd, |window| window) else {
                return Err(gone());
            };
            if blocked(shared, window) {
                return Err(E_FAIL.into());
            }
            let Some((index, generation)) = index else {
                // SAFETY: a live window of this thread.
                return unsafe { SetFocus(Some(hwnd)) }
                    .map(|_| ())
                    .map_err(|_| E_FAIL.into());
            };
            let slot = with_bar(shared, hwnd, |bar, dpi| {
                let s = snapshot(bar, dpi);
                if s.generation != generation {
                    return Err(gone());
                }
                let e = s.elements.get(index).ok_or_else(gone)?;
                let focusable = crate::command_bar_logic::focusable(e.slot, &bar.items);
                if !focusable {
                    return Err(windows::core::Error::from(E_FAIL));
                }
                Ok(e.slot)
            })
            .ok_or_else(gone)??;
            let had_focus = {
                let mut st = shared.state.borrow_mut();
                let Some(bar) = st
                    .shell
                    .windows
                    .get_mut(&window.0)
                    .and_then(|w| w.bar.as_mut())
                else {
                    return Err(gone());
                };
                let had = bar.focus;
                bar.focus = Some(slot);
                // SAFETY: plain query.
                (unsafe { GetFocus() } == hwnd).then_some(had)
            };
            match had_focus {
                // Already in the bar: no WM_SETFOCUS will come, so the
                // move is drawn and announced here.
                Some(had) => {
                    if had != Some(slot) {
                        // SAFETY: plain invalidation of a live window.
                        unsafe {
                            let _ = InvalidateRect(Some(hwnd), None, false);
                        }
                        focus_changed(shared, window);
                    }
                    Ok(())
                }
                // SAFETY: a live window of this thread.
                None => unsafe { SetFocus(Some(hwnd)) }
                    .map(|_| ())
                    .map_err(|_| E_FAIL.into()),
            }
        })
        .ok_or_else(gone)?
    }
}

/// `work` with the window whose bar window is `hwnd`, on the UI thread.
fn with_bar_window_of<T>(
    shared: &Shared,
    hwnd: HWND,
    work: impl FnOnce(WindowId) -> T,
) -> Option<T> {
    let window = {
        let st = shared.state.try_borrow().ok()?;
        window_of_bar(&st, hwnd)?.0
    };
    Some(work(window))
}

#[derive(Clone, Copy)]
enum Act {
    Invoke,
    Expand,
    Collapse,
}

/// The message that activates a bar element from UI Automation: `wparam`
/// is its index among the placed slots, `lparam` the layout generation.
pub(super) fn invoke_message() -> u32 {
    use std::sync::OnceLock;
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| {
        // SAFETY: a static NUL-terminated name.
        let id = unsafe {
            windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW(windows::core::w!(
                "Aluminium.CommandBarInvoke"
            ))
        };
        if id == 0 {
            windows::Win32::UI::WindowsAndMessaging::WM_NULL
        } else {
            id
        }
    })
}

#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IRawElementProviderFragmentRoot,
    Agile = false
)]
struct Root {
    bar: BarRef,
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
            p if p == UIA_ControlTypePropertyId => VARIANT::from(UIA_ToolBarControlTypeId.0),
            p if p == UIA_NamePropertyId => text(BAR_NAME),
            p if p == UIA_IsControlElementPropertyId || p == UIA_IsContentElementPropertyId => {
                VARIANT::from(true)
            }
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        // SAFETY: the window is live while UIA queries its provider.
        unsafe { UiaHostProviderFromHwnd(self.bar.hwnd()) }
    }
}

impl IRawElementProviderFragment_Impl for Root_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        // The window's host provider knows its parent and siblings.
        let s = self.bar.read()?;
        if s.elements.is_empty() {
            return none();
        }
        match direction {
            d if d == NavigateDirection_FirstChild => Ok(self.bar.element(&s, 0).into()),
            d if d == NavigateDirection_LastChild => {
                Ok(self.bar.element(&s, s.elements.len() - 1).into())
            }
            _ => none(),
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
        self.bar.focus(None)
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(self.to_interface())
    }
}

impl IRawElementProviderFragmentRoot_Impl for Root_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        let s = self.bar.read()?;
        let at = s.elements.iter().position(|e| {
            let (l, t, w, h) = e.rect;
            x >= l as f64 && x < (l + w) as f64 && y >= t as f64 && y < (t + h) as f64
        });
        match at {
            Some(index) => Ok(self.bar.element(&s, index).into()),
            None => Ok(self.to_interface()),
        }
    }

    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        let s = self.bar.read()?;
        match s.focused {
            Some(index) => Ok(self.bar.element(&s, index).into()),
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
struct Item {
    bar: BarRef,
    index: usize,
    /// The bar layout this element was made from.
    generation: u32,
}

impl Item {
    fn read(&self) -> Result<(Snapshot, Role)> {
        let s = self.bar.read()?;
        if s.generation != self.generation {
            return Err(gone());
        }
        let role = s.elements.get(self.index).ok_or_else(gone)?.role;
        Ok((s, role))
    }
}

impl IRawElementProviderSimple_Impl for Item_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(options())
    }

    fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        let (_, role) = self.read()?;
        match role {
            Role::Button | Role::Search if pattern == UIA_InvokePatternId => {
                let p: IInvokeProvider = self.to_interface();
                p.cast()
            }
            Role::Toggle(_) if pattern == UIA_TogglePatternId => {
                let p: IToggleProvider = self.to_interface();
                p.cast()
            }
            Role::Overflow if pattern == UIA_ExpandCollapsePatternId => {
                let p: IExpandCollapseProvider = self.to_interface();
                p.cast()
            }
            _ => none(),
        }
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let (s, role) = self.read()?;
        let e = &s.elements[self.index];
        let separator = role == Role::Separator;
        Ok(match property {
            p if p == UIA_ControlTypePropertyId => VARIANT::from(if separator {
                UIA_SeparatorControlTypeId.0
            } else {
                UIA_ButtonControlTypeId.0
            }),
            p if p == UIA_NamePropertyId => text(&e.name),
            p if p == UIA_HelpTextPropertyId => text(&e.help),
            p if p == UIA_IsEnabledPropertyId => VARIANT::from(e.enabled),
            p if p == UIA_IsKeyboardFocusablePropertyId => VARIANT::from(!separator && e.enabled),
            p if p == UIA_HasKeyboardFocusPropertyId => {
                VARIANT::from(s.focused == Some(self.index))
            }
            p if p == UIA_IsControlElementPropertyId => VARIANT::from(true),
            p if p == UIA_IsContentElementPropertyId => VARIANT::from(!separator),
            p if p == UIA_ToggleToggleStatePropertyId => match role {
                Role::Toggle(on) => VARIANT::from(toggle_state(on).0),
                _ => VARIANT::default(),
            },
            p if p == UIA_ExpandCollapseExpandCollapseStatePropertyId => match role {
                Role::Overflow => VARIANT::from(expand_state(s.overflow_open).0),
                _ => VARIANT::default(),
            },
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        none() // not a window of its own
    }
}

impl IRawElementProviderFragment_Impl for Item_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let (s, _) = self.read()?;
        let to = match direction {
            d if d == NavigateDirection_Parent => return Ok(self.bar.root().into()),
            d if d == NavigateDirection_NextSibling => Some(self.index + 1),
            d if d == NavigateDirection_PreviousSibling => self.index.checked_sub(1),
            _ => None,
        };
        match to.filter(|to| *to < s.elements.len()) {
            Some(to) => Ok(self.bar.element(&s, to).into()),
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
        let (s, _) = self.read()?;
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
        self.read()?;
        self.bar.focus(Some((self.index, self.generation)))
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(self.bar.root().into())
    }
}

impl IInvokeProvider_Impl for Item_Impl {
    fn Invoke(&self) -> Result<()> {
        self.bar.act(self.index, self.generation, Act::Invoke)
    }
}

impl IToggleProvider_Impl for Item_Impl {
    fn Toggle(&self) -> Result<()> {
        // The app owns the state: toggling is the command, as a click is.
        self.bar.act(self.index, self.generation, Act::Invoke)
    }

    fn ToggleState(&self) -> Result<ToggleState> {
        match self.read()?.1 {
            Role::Toggle(on) => Ok(toggle_state(on)),
            _ => Err(gone()),
        }
    }
}

impl IExpandCollapseProvider_Impl for Item_Impl {
    fn Expand(&self) -> Result<()> {
        self.bar.act(self.index, self.generation, Act::Expand)
    }

    fn Collapse(&self) -> Result<()> {
        self.bar.act(self.index, self.generation, Act::Collapse)
    }

    fn ExpandCollapseState(&self) -> Result<ExpandCollapseState> {
        Ok(expand_state(self.read()?.0.overflow_open))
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

fn bar_ref(shared: &Rc<Shared>, hwnd: HWND) -> BarRef {
    BarRef {
        hwnd: hwnd.0 as isize,
        session: session_ref(shared),
    }
}

/// Answer `WM_GETOBJECT` for a bar window: its provider for UIA's
/// root-object request, `None` for another object.
pub(super) fn get_object(
    shared: &Rc<Shared>,
    hwnd: HWND,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    if lparam.0 as i32 != UiaRootObjectId {
        return None;
    }
    let provider: IRawElementProviderSimple = bar_ref(shared, hwnd).root().into();
    // SAFETY: the documented reply to WM_GETOBJECT for UiaRootObjectId.
    Some(unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, &provider) })
}

fn listening() -> bool {
    // SAFETY: plain query.
    unsafe { UiaClientsAreListening() }.as_bool()
}

// The events raised, for this crate's tests: the element's name and what
// was raised ("IsEnabled", "ToggleState", "ExpandCollapseState", "Focus").
// Recorded whether or not a client listens.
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

/// Whether events are worth working out: a client listens (or a test
/// records them).
fn wanted() -> bool {
    cfg!(test) || listening()
}

/// Raise property `property`'s change on `provider` (element `name`).
fn raise_property(
    provider: &IRawElementProviderSimple,
    name: &str,
    what: &'static str,
    property: UIA_PROPERTY_ID,
    old: &VARIANT,
    new: &VARIANT,
) {
    record(name, what);
    if listening() {
        // SAFETY: a provider of this thread; the variants outlive the call.
        let _ = unsafe { UiaRaiseAutomationPropertyChangedEvent(provider, property, old, new) };
    }
}

fn bar_hwnd(shared: &Shared, window: WindowId) -> Option<HWND> {
    let st = shared.state.try_borrow().ok()?;
    st.shell
        .windows
        .get(&window.0)?
        .bar
        .as_ref()
        .map(|b| b.hwnd)
}

/// The bar's items or layout changed: the elements a client holds are no
/// longer available, and the bar's children are new.
pub(super) fn structure_changed(shared: &Rc<Shared>, window: WindowId) {
    if !listening() {
        return;
    }
    let Some(hwnd) = bar_hwnd(shared, window) else {
        return;
    };
    let root: IRawElementProviderSimple = bar_ref(shared, hwnd).root().into();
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

/// The element of `window`'s bar for `pick`, with the snapshot it is from.
fn element_for(
    shared: &Rc<Shared>,
    window: WindowId,
    pick: impl FnOnce(&Snapshot) -> Option<usize>,
) -> Option<(IRawElementProviderSimple, Snapshot, usize)> {
    let hwnd = bar_hwnd(shared, window)?;
    let s = with_bar(shared, hwnd, snapshot)?;
    let index = pick(&s)?;
    let item: IRawElementProviderSimple = bar_ref(shared, hwnd).element(&s, index).into();
    Some((item, s, index))
}

/// Item `item`'s state changed: its enabled state (`enabled`) and or its
/// checked state (`checked`). Only what changed is raised.
pub(super) fn state_changed(
    shared: &Rc<Shared>,
    window: WindowId,
    item: ToolbarItemId,
    enabled: bool,
    checked: bool,
) {
    if !wanted() || !(enabled || checked) {
        return;
    }
    let index = with_bar_window(shared, window, |bar| bar.index_of(item)).flatten();
    let Some(index) = index else {
        return;
    };
    let Some((provider, s, at)) = element_for(shared, window, |s| {
        s.elements.iter().position(|e| e.slot.item() == Some(index))
    }) else {
        return; // in the overflow: the menu is made when it opens
    };
    let e = &s.elements[at];
    if enabled {
        raise_property(
            &provider,
            &e.name,
            "IsEnabled",
            UIA_IsEnabledPropertyId,
            &VARIANT::from(!e.enabled),
            &VARIANT::from(e.enabled),
        );
    }
    if let (true, Role::Toggle(on)) = (checked, e.role) {
        raise_property(
            &provider,
            &e.name,
            "ToggleState",
            UIA_ToggleToggleStatePropertyId,
            &VARIANT::from(toggle_state(!on).0),
            &VARIANT::from(toggle_state(on).0),
        );
    }
}

fn with_bar_window<T>(
    shared: &Shared,
    window: WindowId,
    work: impl FnOnce(&CommandBar) -> T,
) -> Option<T> {
    let st = shared.state.try_borrow().ok()?;
    st.shell.windows.get(&window.0)?.bar.as_ref().map(work)
}

/// The keyboard moved within the bar (or into it).
pub(super) fn focus_changed(shared: &Rc<Shared>, window: WindowId) {
    if !wanted() {
        return;
    }
    if let Some((provider, s, at)) = element_for(shared, window, |s| s.focused) {
        record(&s.elements[at].name, "Focus");
        if listening() {
            // SAFETY: a provider of this thread.
            let _ =
                unsafe { UiaRaiseAutomationEvent(&provider, UIA_AutomationFocusChangedEventId) };
        }
    }
}

/// The overflow menu opened or closed.
pub(super) fn overflow_changed(shared: &Rc<Shared>, window: WindowId, open: bool) {
    if !wanted() {
        return;
    }
    let Some((provider, s, at)) = element_for(shared, window, |s| {
        s.elements.iter().position(|e| e.role == Role::Overflow)
    }) else {
        return;
    };
    raise_property(
        &provider,
        &s.elements[at].name,
        "ExpandCollapseState",
        UIA_ExpandCollapseExpandCollapseStatePropertyId,
        &VARIANT::from(expand_state(!open).0),
        &VARIANT::from(expand_state(open).0),
    );
}

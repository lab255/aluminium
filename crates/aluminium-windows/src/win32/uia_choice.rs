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

use std::rc::Rc;

use aluminium_core::protocol::{AccessibilityRole, NativeParent, WidgetId, WidgetKind};

use super::a11y::effectively_hidden;
use super::asked::{refused, Bound, What};
use super::state::ContentState;
use super::util::{key, text_variant as text};
use super::Win32Content;

use windows::core::{implement, IUnknown, IUnknownImpl, Interface, Result, BOOL};
use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, LRESULT, RECT, WPARAM};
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
    StructureChangeType_ChildrenInvalidated, UIA_AutomationIdPropertyId, UIA_ControlTypePropertyId,
    UIA_GroupControlTypeId, UIA_HasKeyboardFocusPropertyId, UIA_HelpTextPropertyId,
    UIA_IsContentElementPropertyId, UIA_IsControlElementPropertyId, UIA_IsEnabledPropertyId,
    UIA_IsKeyboardFocusablePropertyId, UIA_IsRequiredForFormPropertyId, UIA_NamePropertyId,
    UIA_RadioButtonControlTypeId, UIA_SelectionItemPatternId,
    UIA_SelectionItem_ElementSelectedEventId, UIA_SelectionPatternId, UiaAppendRuntimeId,
    UiaClientsAreListening, UiaHostProviderFromHwnd, UiaRaiseAutomationEvent,
    UiaRaiseStructureChangedEvent, UiaRect, UiaReturnRawElementProvider, UiaRootObjectId,
    UIA_E_ELEMENTNOTAVAILABLE, UIA_E_ELEMENTNOTENABLED, UIA_E_INVALIDOPERATION, UIA_PATTERN_ID,
    UIA_PROPERTY_ID,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

/// The group: each call reads the widget on the UI thread.
#[derive(Clone, Copy)]
struct Group {
    of: Bound,
}

/// What the group reports, read from its widget on the UI thread.
struct Choice {
    items: Vec<String>,
    selected: usize,
    enabled: bool,
    label: String,
    help: String,
    identifier: String,
    shown: bool,
    required: bool,
    /// The user can reach the group with the keyboard.
    focusable: bool,
    /// The group has the keyboard focus.
    focused: bool,
    /// The surfaces the options are drawn in and their windows, if there is
    /// one for each.
    parts: Vec<(WidgetId, isize)>,
}

impl Choice {
    /// The options as they are now: an option element made from them
    /// answers only while they stay the same.
    fn generation(&self) -> u32 {
        generation(&self.items)
    }
}

/// A fingerprint of a list of options.
fn generation(items: &[String]) -> u32 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    items.hash(&mut hasher);
    // Nonzero and positive, as a runtime id part.
    (hasher.finish() as u32 & 0x7fff_ffff).max(1)
}

/// Widget `id` as a themed choice, if it is one.
fn is_choice(st: &ContentState, id: WidgetId) -> bool {
    st.widgets.get(&id.0).is_some_and(|w| {
        w.kind == WidgetKind::Surface
            && w.a11y.role == Some(AccessibilityRole::RadioGroup)
            && !w.a11y.themed.items.is_empty()
    })
}

/// The error for an element whose widget or option is gone.
fn gone() -> windows::core::Error {
    windows::core::HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32).into()
}

/// An option that a client chose, on its way.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Chosen {
    group: WidgetId,
    index: usize,
    /// Of the options as they were ([`Choice::generation`]).
    generation: u32,
}

impl Chosen {
    /// Whether the group is a choice still, enabled, and has the option, drawn
    /// in surface `part`.
    pub(super) fn is_still(
        &self,
        shared: &Win32Content,
        st: &ContentState,
        part: WidgetId,
    ) -> bool {
        let group = st.widgets.get(&self.group.0);
        let choice = group.and_then(|group| read_choice(shared, group.hwnd));
        choice.is_some_and(|c| {
            c.enabled
                && c.generation() == self.generation
                && c.parts.get(self.index).is_some_and(|(id, _)| *id == part)
        })
    }
}

/// Read choice `hwnd` of `shared` (on the UI thread).
fn read_choice(shared: &Win32Content, hwnd: HWND) -> Option<Choice> {
    let st = shared.try_state().ok()?;
    let id = *st.widget_ids.get(&key(hwnd))?;
    if !is_choice(&st, id) {
        return None;
    }
    let w = st.widgets.get(&id.0)?;
    let a = &w.a11y;
    let parts: Vec<_> = super::order::document_children(&st, NativeParent::SurfaceContent(id))
        .into_iter()
        .filter_map(|c| Some((c, st.widgets.get(&c.0)?)))
        .filter(|(_, c)| c.kind == WidgetKind::Surface && !c.backdrop && !c.hidden)
        .map(|(id, c)| (id, c.hwnd.0 as isize))
        .collect();
    Some(Choice {
        selected: a.themed.selected,
        enabled: a.themed.enabled,
        focusable: w.focusable && a.themed.enabled,
        label: a.label.clone(),
        help: a.help.clone(),
        identifier: a.identifier.clone(),
        shown: !effectively_hidden(&st, id),
        required: a.required,
        // SAFETY: plain query, on the UI thread (whose focus it is).
        focused: unsafe { GetFocus() } == hwnd,
        parts: if parts.len() == a.themed.items.len() {
            parts
        } else {
            Vec::new()
        },
        items: a.themed.items.clone(),
    })
}

impl Group {
    /// Run `work` on the choice as it is now, on the UI thread.
    fn with<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Rc<Win32Content>, HWND, Choice) -> T + Send + 'static,
    ) -> Result<T> {
        self.of.with(move |shared, hwnd, _| {
            let choice = read_choice(shared, hwnd).ok_or_else(gone)?;
            Ok(work(shared, hwnd, choice))
        })
    }

    fn read(&self) -> Result<Choice> {
        self.with(|_, _, c| c)
    }

    fn root(&self) -> Root {
        Root { group: *self }
    }

    /// Option `index` of the options `c` has now.
    fn option(&self, c: &Choice, index: usize) -> Item {
        Item {
            group: *self,
            index,
            generation: c.generation(),
        }
    }

    /// Focus the group (which has the focus for its options).
    fn focus(&self) -> Result<()> {
        self.with(|_, hwnd, _| {
            // SAFETY: a live window of this thread.
            unsafe { SetFocus(Some(hwnd)) }.is_ok()
        })?
        .then_some(())
        .ok_or_else(|| E_FAIL.into())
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
        unsafe { UiaHostProviderFromHwnd(self.group.of.hwnd()) }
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
            d if d == NavigateDirection_FirstChild => Ok(self.group.option(&c, 0).into()),
            d if d == NavigateDirection_LastChild => {
                Ok(self.group.option(&c, c.items.len() - 1).into())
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
        self.group.focus()
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(self.to_interface())
    }
}

impl IRawElementProviderFragmentRoot_Impl for Root_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        let c = self.group.read()?;
        let at = c.parts.iter().position(|(_, part)| {
            let r = screen_rect(HWND(*part as *mut _));
            x >= r.left as f64 && x < r.right as f64 && y >= r.top as f64 && y < r.bottom as f64
        });
        match at {
            Some(index) => Ok(self.group.option(&c, index).into()),
            None => Ok(self.to_interface()),
        }
    }

    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        let c = self.group.read()?;
        if c.focused && c.selected < c.items.len() {
            return Ok(self.group.option(&c, c.selected).into());
        }
        none()
    }
}

impl ISelectionProvider_Impl for Root_Impl {
    fn GetSelection(&self) -> Result<*mut SAFEARRAY> {
        let c = self.group.read()?;
        let selected: Option<IRawElementProviderSimple> =
            (c.selected < c.items.len()).then(|| self.group.option(&c, c.selected).into());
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
    /// The options this element was made from ([`Choice::generation`]):
    /// once they change it is no longer available, so a client holding it
    /// does not reach a different option at the same place.
    generation: u32,
}

impl Item {
    /// The choice as it is now, if this option is still one of it.
    fn read(&self) -> Result<Choice> {
        let c = self.group.read()?;
        if c.generation() != self.generation || self.index >= c.items.len() {
            return Err(gone());
        }
        Ok(c)
    }
}

impl IRawElementProviderSimple_Impl for Item_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(options())
    }

    fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        self.read()?;
        if pattern == UIA_SelectionItemPatternId {
            let item: ISelectionItemProvider = self.to_interface();
            return item.cast();
        }
        none()
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let c = self.read()?;
        Ok(match property {
            p if p == UIA_ControlTypePropertyId => VARIANT::from(UIA_RadioButtonControlTypeId.0),
            p if p == UIA_NamePropertyId => text(&c.items[self.index]),
            p if p == UIA_IsEnabledPropertyId => VARIANT::from(c.enabled),
            p if p == UIA_IsKeyboardFocusablePropertyId => VARIANT::from(c.focusable),
            p if p == UIA_HasKeyboardFocusPropertyId => {
                VARIANT::from(c.focused && c.selected == self.index)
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
        let c = self.read()?;
        let to = match direction {
            d if d == NavigateDirection_Parent => return Ok(self.group.root().into()),
            d if d == NavigateDirection_NextSibling => Some(self.index + 1),
            d if d == NavigateDirection_PreviousSibling => self.index.checked_sub(1),
            _ => None,
        };
        match to.filter(|to| *to < c.items.len()) {
            Some(to) => Ok(self.group.option(&c, to).into()),
            None => none(),
        }
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        // The options' generation is part of the id: an option of a new
        // list is a new element.
        let id = [
            UiaAppendRuntimeId as i32,
            self.generation as i32,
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
        let c = self.read()?;
        Ok(c.parts
            .get(self.index)
            .map(|(_, part)| {
                let r = screen_rect(HWND(*part as *mut _));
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
        self.read()?;
        self.group.focus()
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(self.group.root().into())
    }
}

impl ISelectionItemProvider_Impl for Item_Impl {
    fn Select(&self) -> Result<()> {
        let (index, generation) = (self.index, self.generation);
        // Checked and posted on the UI thread, against the options as they
        // are now, and again as the message comes.
        self.group.of.with(move |shared, hwnd, group| {
            let c = read_choice(shared, hwnd).ok_or_else(gone)?;
            if c.generation() != generation || index >= c.items.len() {
                return Err(gone());
            }
            if !c.enabled {
                return Err(refused(UIA_E_ELEMENTNOTENABLED));
            }
            let (id, part) = *c.parts.get(index).ok_or_else(gone)?;
            let option = Chosen {
                group,
                index,
                generation,
            };
            // As invoking a clickable surface does: one click, from the
            // part's own message handling.
            super::asked::ask(shared, HWND(part as *mut _), id, |w| match w.clickable {
                true => Ok(Some(What::Choose(option))),
                false => Err(refused(UIA_E_INVALIDOPERATION)),
            })
        })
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
        Ok((self.read()?.selected == self.index).into())
    }

    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        self.read()?;
        Ok(self.group.root().into())
    }
}

fn screen_rect(hwnd: HWND) -> RECT {
    let mut rect = RECT::default();
    // SAFETY: rect is valid for writes.
    let _ = unsafe { GetWindowRect(hwnd, &mut rect) };
    rect
}

fn group(shared: &Rc<Win32Content>, hwnd: HWND) -> Option<Group> {
    let st = shared.state.borrow();
    let id = *st.widget_ids.get(&key(hwnd))?;
    is_choice(&st, id).then(|| Group {
        of: Bound::new(shared, hwnd, id),
    })
}

/// Option `index` of choice `hwnd`, as a client has it.
#[cfg(test)]
pub(super) fn option(
    shared: &Rc<Win32Content>,
    hwnd: HWND,
    index: usize,
) -> ISelectionItemProvider {
    let group = group(shared, hwnd).expect("a choice");
    let choice = read_choice(shared, hwnd).expect("a choice");
    group.option(&choice, index).into()
}

/// Answer `WM_GETOBJECT` for a themed choice's window: its provider for
/// UIA's root-object request, `None` for another object or window.
pub(super) fn get_object(
    shared: &Rc<Win32Content>,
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
pub(super) fn selection_changed(shared: &Rc<Win32Content>, id: WidgetId) {
    // SAFETY: plain query.
    if !unsafe { UiaClientsAreListening() }.as_bool() {
        return;
    }
    let hwnd = shared.state.borrow().widgets.get(&id.0).map(|w| w.hwnd);
    let Some((group, c)) =
        hwnd.and_then(|hwnd| Some((group(shared, hwnd)?, read_choice(shared, hwnd)?)))
    else {
        return;
    };
    if c.selected < c.items.len() {
        let item: IRawElementProviderSimple = group.option(&c, c.selected).into();
        // SAFETY: a provider of this thread; UIA takes its own reference.
        let _ = unsafe { UiaRaiseAutomationEvent(&item, UIA_SelectionItem_ElementSelectedEventId) };
    }
}

/// Widget `id`'s options changed: the option elements a client holds are
/// no longer available, and the group's children are new.
pub(super) fn options_changed(shared: &Rc<Win32Content>, id: WidgetId) {
    // SAFETY: plain query.
    if !unsafe { UiaClientsAreListening() }.as_bool() {
        return;
    }
    let hwnd = shared.state.borrow().widgets.get(&id.0).map(|w| w.hwnd);
    let Some(group) = hwnd.and_then(|hwnd| group(shared, hwnd)) else {
        return;
    };
    let root: IRawElementProviderSimple = group.root().into();
    // SAFETY: a provider of this thread; for ChildrenInvalidated the
    // runtime id is the parent's own, which UIA takes from the provider
    // (an empty array).
    let _ = unsafe {
        UiaRaiseStructureChangedEvent(
            &root,
            StructureChangeType_ChildrenInvalidated,
            std::ptr::null_mut(),
            0,
        )
    };
}

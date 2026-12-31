//! UI Automation for a surface assistive technology may act on
//! (`AccessibilityActions`): a row of a composed list, or an app's own
//! surface that offers the same.
//!
//! The system's proxy for such a window knows that it is selected, and no
//! more: its `SelectionItem` selects nothing. This provider has `Invoke`
//! where the surface offers `Press` (or is clickable), and `SelectionItem`
//! where it offers a selection, or is selected. What is not offered is
//! refused as a native list refuses it: adding to a selection of one is
//! `UIA_E_INVALIDOPERATION`, and what is disabled or behind a dialog is
//! `UIA_E_ELEMENTNOTENABLED`. Selecting leaves the focus where it is.
//!
//! An action is posted to the surface's window, as Invoke is everywhere, and
//! checked again when it arrives: a row that is gone has no window, and its
//! list may offer something else by then.
//!
//! The provider replaces the window's MSAA proxy, so like the others
//! (`uia_provider.rs`) it reports the name, help and automation id itself.
//! A role whose control has patterns of its own (a check box, a slider)
//! keeps the proxy, or its own provider, and offers its press as the default
//! action (`surface_acc.rs`).

use std::rc::Rc;

use aluminium_core::protocol::{
    AccessibilityAction, AccessibilityActions, AccessibilityRole, Event, WidgetId, WidgetKind,
};

use super::a11y::effectively_hidden;
use super::state::WidgetData;
use super::ui_thread::{on_ui, session_ref, SessionRef};
use super::uia_provider::gone;
use super::util::{key, text_variant as text};
use super::Win32Content;

use windows::core::{implement, IUnknown, IUnknownImpl, Interface, Result, BOOL};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    IInvokeProvider, IInvokeProvider_Impl, IRawElementProviderSimple,
    IRawElementProviderSimple_Impl, ISelectionItemProvider, ISelectionItemProvider_Impl,
    ProviderOptions, ProviderOptions_ServerSideProvider, ProviderOptions_UseComThreading,
    UIA_AutomationIdPropertyId, UIA_ButtonControlTypeId, UIA_ControlTypePropertyId,
    UIA_GroupControlTypeId, UIA_HelpTextPropertyId, UIA_InvokePatternId,
    UIA_IsContentElementPropertyId, UIA_IsControlElementPropertyId, UIA_IsEnabledPropertyId,
    UIA_IsKeyboardFocusablePropertyId, UIA_IsRequiredForFormPropertyId, UIA_ListItemControlTypeId,
    UIA_NamePropertyId, UIA_SelectionItemIsSelectedPropertyId, UIA_SelectionItemPatternId,
    UIA_SelectionItem_ElementAddedToSelectionEventId,
    UIA_SelectionItem_ElementRemovedFromSelectionEventId, UIA_SelectionItem_ElementSelectedEventId,
    UiaClientsAreListening, UiaHostProviderFromHwnd, UiaRaiseAutomationEvent,
    UiaRaiseAutomationPropertyChangedEvent, UiaReturnRawElementProvider, UiaRootObjectId,
    UIA_CONTROLTYPE_ID, UIA_E_ELEMENTNOTENABLED, UIA_E_INVALIDOPERATION, UIA_PATTERN_ID,
    UIA_PROPERTY_ID,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

/// The surface `hwnd` of a session: plain data, read on the UI thread
/// (`ui_thread.rs`) by each call, whichever thread COM makes it on.
#[implement(
    IRawElementProviderSimple,
    IInvokeProvider,
    ISelectionItemProvider,
    Agile = false
)]
struct Acted {
    hwnd: isize,
    session: SessionRef<Win32Content>,
}

/// What it reports, read from its widget.
struct Read {
    kind: UIA_CONTROLTYPE_ID,
    actions: AccessibilityActions,
    clickable: bool,
    enabled: bool,
    /// The user may act on it now (`set_aside::may_change`).
    reachable: bool,
    selected: bool,
    focusable: bool,
    name: String,
    help: String,
    identifier: String,
    shown: bool,
    required: bool,
}

/// The control type of a surface with `role` that this provider serves,
/// which is the one the proxy gives it (`a11y.rs`).
fn control_type(role: Option<AccessibilityRole>, clickable: bool) -> Option<UIA_CONTROLTYPE_ID> {
    match role {
        None if clickable => Some(UIA_ButtonControlTypeId),
        None | Some(AccessibilityRole::Group) => Some(UIA_GroupControlTypeId),
        Some(AccessibilityRole::Button) => Some(UIA_ButtonControlTypeId),
        Some(AccessibilityRole::ListItem) => Some(UIA_ListItemControlTypeId),
        Some(_) => None,
    }
}

fn served(w: &WidgetData) -> bool {
    w.kind == WidgetKind::Surface
        && !w.a11y.actions.is_empty()
        && control_type(w.a11y.role, w.clickable).is_some()
}

/// Read surface `hwnd` of `shared` (on the UI thread).
fn read(shared: &Win32Content, hwnd: HWND) -> Option<Read> {
    let (mut found, unnamed) = {
        let st = shared.state.try_borrow().ok()?;
        let id = *st.content.widget_ids.get(&key(hwnd))?;
        let w = st.content.widgets.get(&id.0)?;
        let a = &w.a11y;
        let found = Read {
            kind: control_type(a.role, w.clickable).unwrap_or(UIA_GroupControlTypeId),
            actions: a.actions,
            clickable: w.clickable,
            enabled: a.themed.enabled,
            reachable: super::set_aside::may_change(shared, hwnd),
            selected: a.selected,
            focusable: w.focusable && a.themed.enabled,
            name: a.label.clone(),
            help: a.help.clone(),
            identifier: a.identifier.clone(),
            shown: !effectively_hidden(&st, id),
            required: a.required,
        };
        (found, super::a11y::content_names(w.kind, a, w.clickable))
    };
    if unnamed {
        found.name = super::surface_acc::text_inside(shared, hwnd);
    }
    Some(found)
}

fn refused(code: u32) -> windows::core::Error {
    windows::core::HRESULT(code as i32).into()
}

impl Read {
    /// Whether it has the pattern that selects.
    fn selects(&self) -> bool {
        self.selected
            || self.actions.contains(AccessibilityActions::SELECT)
            || self.actions.contains(AccessibilityActions::EXTEND)
    }

    /// `Err`: the user may not act on it now.
    fn may_act(&self) -> Result<()> {
        if self.enabled && self.reachable {
            Ok(())
        } else {
            Err(refused(UIA_E_ELEMENTNOTENABLED))
        }
    }
}

impl Acted {
    fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut _)
    }

    fn read(&self) -> Result<Read> {
        let hwnd = self.hwnd;
        on_ui(self.session, self.hwnd(), move |shared| {
            read(shared, HWND(hwnd as *mut _))
        })
        .flatten()
        .ok_or_else(gone)
    }

    /// Ask for `action` from the surface's own message handling, unless the
    /// surface is `already` so.
    fn ask(&self, action: AccessibilityAction, already: fn(&Read) -> bool) -> Result<()> {
        let now = self.read()?;
        now.may_act()?;
        if already(&now) {
            return Ok(());
        }
        let code = CODES.iter().position(|of| *of == action);
        let Some(code) = code.filter(|_| now.actions.offers(action)) else {
            return Err(refused(UIA_E_INVALIDOPERATION));
        };
        self.post(super::window::action_message(), code)
    }

    fn post(&self, message: u32, code: usize) -> Result<()> {
        // SAFETY: posting to the surface's window (a stale handle fails).
        unsafe { PostMessageW(Some(self.hwnd()), message, WPARAM(code), LPARAM(0)) }
    }
}

/// What the message carries for each.
const CODES: [AccessibilityAction; 3] = [
    AccessibilityAction::Select,
    AccessibilityAction::AddToSelection,
    AccessibilityAction::RemoveFromSelection,
];

/// No pattern or container: a null answer with `S_OK`.
fn none<T>() -> Result<T> {
    Err(windows::core::Error::empty())
}

impl IRawElementProviderSimple_Impl for Acted_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading)
    }

    fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        let now = self.read()?;
        let presses = now.clickable || now.actions.offers(AccessibilityAction::Press);
        match pattern {
            p if p == UIA_InvokePatternId && presses => {
                self.to_interface::<IInvokeProvider>().cast()
            }
            p if p == UIA_SelectionItemPatternId && now.selects() => {
                self.to_interface::<ISelectionItemProvider>().cast()
            }
            _ => none(),
        }
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let Ok(now) = self.read() else {
            return Ok(VARIANT::default());
        };
        Ok(match property {
            p if p == UIA_ControlTypePropertyId => VARIANT::from(now.kind.0),
            p if p == UIA_NamePropertyId => text(&now.name),
            p if p == UIA_HelpTextPropertyId => text(&now.help),
            p if p == UIA_AutomationIdPropertyId => text(&now.identifier),
            p if p == UIA_IsEnabledPropertyId => VARIANT::from(now.enabled),
            // Whether it has the focus is the host provider's to say.
            p if p == UIA_IsKeyboardFocusablePropertyId => VARIANT::from(now.focusable),
            p if p == UIA_IsControlElementPropertyId || p == UIA_IsContentElementPropertyId => {
                VARIANT::from(now.shown)
            }
            p if p == UIA_IsRequiredForFormPropertyId => VARIANT::from(now.required),
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        // SAFETY: the window is live while UIA queries its provider.
        unsafe { UiaHostProviderFromHwnd(self.hwnd()) }
    }
}

impl IInvokeProvider_Impl for Acted_Impl {
    fn Invoke(&self) -> Result<()> {
        self.read()?.may_act()?;
        self.post(super::window::invoke_message(), 0)
    }
}

impl ISelectionItemProvider_Impl for Acted_Impl {
    fn Select(&self) -> Result<()> {
        // Selected already, it may not be alone.
        self.ask(AccessibilityAction::Select, |_| false)
    }

    fn AddToSelection(&self) -> Result<()> {
        self.ask(AccessibilityAction::AddToSelection, |now| now.selected)
    }

    fn RemoveFromSelection(&self) -> Result<()> {
        self.ask(AccessibilityAction::RemoveFromSelection, |now| {
            !now.selected
        })
    }

    fn IsSelected(&self) -> Result<BOOL> {
        Ok(self.read()?.selected.into())
    }

    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        // The list has no Selection pattern a client could ask there.
        none()
    }
}

/// Surface `hwnd`'s provider, if it has this one.
pub(super) fn provider(shared: &Rc<Win32Content>, hwnd: HWND) -> Option<IRawElementProviderSimple> {
    let st = shared.state.try_borrow().ok()?;
    let id = st.content.widget_ids.get(&key(hwnd))?;
    let w = st.content.widgets.get(&id.0)?;
    served(w).then(|| {
        Acted {
            hwnd: hwnd.0 as isize,
            session: session_ref(shared),
        }
        .into()
    })
}

/// Answer `WM_GETOBJECT` for such a surface's window: its provider for UIA's
/// root-object request, `None` for another object or window.
pub(super) fn get_object(
    shared: &Rc<Win32Content>,
    hwnd: HWND,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    if lparam.0 as i32 != UiaRootObjectId {
        return None;
    }
    let provider = provider(shared, hwnd)?;
    // SAFETY: the documented reply to WM_GETOBJECT for UiaRootObjectId.
    Some(unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, &provider) })
}

/// Surface `hwnd` is asked for the action the message's `code` names, or for
/// its press: told to the core if it is still offered and the user may act on
/// the surface. `false`: it offers no such action.
pub(super) fn act(shared: &Rc<Win32Content>, hwnd: HWND, code: Option<usize>) -> bool {
    let action = match code {
        Some(code) => CODES.get(code).copied(),
        None => Some(AccessibilityAction::Press),
    };
    let offered = action.and_then(|action| {
        let st = shared.state.try_borrow().ok()?;
        let id = *st.content.widget_ids.get(&key(hwnd))?;
        let w = st.content.widgets.get(&id.0)?;
        (w.a11y.actions.offers(action) && w.a11y.themed.enabled).then_some((id, action))
    });
    let Some((id, action)) = offered else {
        return false;
    };
    if super::set_aside::may_change(shared, hwnd) {
        shared
            .shell
            .deliver_now(Event::AccessibilityAction { id, action });
    }
    true
}

/// Surface `id` was selected, or is no more: tell whoever listens.
pub(super) fn selected_changed(shared: &Rc<Win32Content>, id: WidgetId) {
    // SAFETY: plain query.
    if !unsafe { UiaClientsAreListening() }.as_bool() {
        return;
    }
    let found = {
        let st = shared.state.borrow();
        let w = st.content.widgets.get(&id.0);
        w.map(|w| (w.hwnd, w.a11y.selected, w.a11y.actions))
    };
    let Some((hwnd, selected, actions)) = found else {
        return;
    };
    let Some(provider) = provider(shared, hwnd) else {
        return;
    };
    let several = actions.contains(AccessibilityActions::EXTEND);
    let event = match (selected, several) {
        (true, false) => Some(UIA_SelectionItem_ElementSelectedEventId),
        (true, true) => Some(UIA_SelectionItem_ElementAddedToSelectionEventId),
        (false, true) => Some(UIA_SelectionItem_ElementRemovedFromSelectionEventId),
        // Another row's is told, which says it.
        (false, false) => None,
    };
    let (old, new) = (VARIANT::from(!selected), VARIANT::from(selected));
    // SAFETY: a provider of this thread; UIA takes its own reference.
    unsafe {
        let property = UIA_SelectionItemIsSelectedPropertyId;
        let _ = UiaRaiseAutomationPropertyChangedEvent(&provider, property, &old, &new);
        if let Some(event) = event {
            let _ = UiaRaiseAutomationEvent(&provider, event);
        }
    }
}

/// What a client does with `action` on surface `hwnd`, for the test driver:
/// the pattern's method, on the provider UIA gets.
pub(super) fn perform(
    shared: &Rc<Win32Content>,
    hwnd: HWND,
    action: AccessibilityAction,
) -> Result<()> {
    let provider = provider(shared, hwnd).ok_or_else(gone)?;
    // SAFETY: calls on a provider of this thread. (A null pattern is an error
    // with a code of success.)
    unsafe {
        if action == AccessibilityAction::Press {
            let pattern = provider.GetPatternProvider(UIA_InvokePatternId)?;
            return pattern.cast::<IInvokeProvider>()?.Invoke();
        }
        let pattern = provider.GetPatternProvider(UIA_SelectionItemPatternId)?;
        let item: ISelectionItemProvider = pattern.cast()?;
        match action {
            AccessibilityAction::Select => item.Select(),
            AccessibilityAction::AddToSelection => item.AddToSelection(),
            AccessibilityAction::RemoveFromSelection => item.RemoveFromSelection(),
            _ => Err(refused(UIA_E_INVALIDOPERATION)),
        }
    }
}

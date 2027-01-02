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
//! A themed slider, progress bar or spin button (a surface with that role
//! and a range) answers the same request with a range provider, which
//! adds the `RangeValue` pattern: its value, minimum and maximum, read
//! from the surface's current state, so an assistive client can query the
//! actual range (the MSAA annotations carry only a value string). With an
//! `AccessibilityRange` the client can also set it, and where that gives
//! the value in words ("March") the `Value` pattern reads them.
//!
//! A themed radio group or segmented control has its own provider, with its
//! options as elements (`uia_choice.rs`).
//!
//! A web view's host window answers the same way with a Document control
//! type (the dump's web area): UIA reports a plain window as a pane, and
//! its MSAA role annotation does not change the control type.

use std::rc::Rc;

use aluminium_core::protocol::{AccessibilityRange, AccessibilityRole, Event, WidgetId};

use super::a11y::{effectively_hidden, HEADING_CONTROL_TYPE};
use super::asked::{refused, Bound, What};
use super::state::WidgetData;
use super::util::{key, text_variant};
use super::Win32Content;

use windows::core::{implement, IUnknown, IUnknownImpl, Interface, Result, BSTR, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    HeadingLevel1, IInvokeProvider, IInvokeProvider_Impl, IRangeValueProvider,
    IRangeValueProvider_Impl, IRawElementProviderSimple, IRawElementProviderSimple_Impl,
    IValueProvider, IValueProvider_Impl, ProviderOptions, ProviderOptions_ServerSideProvider,
    ProviderOptions_UseComThreading, UIA_AutomationIdPropertyId, UIA_ControlTypePropertyId,
    UIA_DocumentControlTypeId, UIA_HeadingLevelPropertyId, UIA_HelpTextPropertyId,
    UIA_InvokePatternId, UIA_IsContentElementPropertyId, UIA_IsControlElementPropertyId,
    UIA_IsEnabledPropertyId, UIA_IsKeyboardFocusablePropertyId, UIA_IsRequiredForFormPropertyId,
    UIA_LocalizedControlTypePropertyId, UIA_NamePropertyId, UIA_ProgressBarControlTypeId,
    UIA_RangeValueLargeChangePropertyId, UIA_RangeValueMaximumPropertyId,
    UIA_RangeValueMinimumPropertyId, UIA_RangeValuePatternId, UIA_RangeValueSmallChangePropertyId,
    UIA_RangeValueValuePropertyId, UIA_SliderControlTypeId, UIA_SpinnerControlTypeId,
    UIA_TextControlTypeId, UIA_ThumbControlTypeId, UIA_ValuePatternId, UIA_ValueValuePropertyId,
    UiaClientsAreListening, UiaHostProviderFromHwnd, UiaRaiseAutomationPropertyChangedEvent,
    UiaReturnRawElementProvider, UiaRootObjectId, UIA_E_ELEMENTNOTENABLED, UIA_PATTERN_ID,
    UIA_PROPERTY_ID,
};

/// The heading provider. It holds plain data; each call reads the widget
/// on the UI thread (`ui_thread.rs`), whichever thread COM calls it on.
#[implement(IRawElementProviderSimple, IInvokeProvider, Agile = false)]
struct HeadingProvider {
    of: Bound,
    /// What the window is: a heading, or a web view's host.
    role: Role,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Role {
    Heading,
    WebArea,
}

impl HeadingProvider {
    /// Read the widget's current state on the UI thread: `Err` if it is gone.
    fn with_widget<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Win32Content, WidgetId) -> T + Send + 'static,
    ) -> Result<T> {
        self.of.with(move |shared, _, id| Ok(f(shared, id)))
    }
}

/// The error for an element whose window or session is gone.
pub(super) fn gone() -> windows::core::Error {
    windows::core::HRESULT(windows::Win32::UI::Accessibility::UIA_E_ELEMENTNOTAVAILABLE as i32)
        .into()
}

/// A property value, as the UI thread hands it over.
enum Value {
    Empty,
    Int(i32),
    Bool(bool),
    Text(String),
}

impl From<Value> for VARIANT {
    fn from(value: Value) -> VARIANT {
        match value {
            Value::Empty => VARIANT::default(),
            Value::Int(v) => VARIANT::from(v),
            Value::Bool(v) => VARIANT::from(v),
            Value::Text(v) => text_variant(&v),
        }
    }
}

impl IRawElementProviderSimple_Impl for HeadingProvider_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading)
    }

    fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        let clickable = self.with_widget(|shared, id| {
            shared
                .state
                .borrow()
                .widgets
                .get(&id.0)
                .is_some_and(super::surface_acc::pressable)
        })?;
        if pattern == UIA_InvokePatternId && clickable && self.role == Role::Heading {
            let invoke: IInvokeProvider = self.to_interface();
            return invoke.cast();
        }
        // No such pattern: a null provider with S_OK.
        Err(windows::core::Error::empty())
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let role = self.role;
        let value = self.with_widget(move |shared, id| {
            let st = shared.state.borrow();
            let Some(w) = st.widgets.get(&id.0) else {
                return Value::Empty;
            };
            match property {
                p if p == UIA_HeadingLevelPropertyId && role == Role::Heading => {
                    Value::Int(HeadingLevel1.0)
                }
                p if p == UIA_ControlTypePropertyId => Value::Int(match role {
                    Role::Heading => UIA_TextControlTypeId.0,
                    Role::WebArea => UIA_DocumentControlTypeId.0,
                }),
                p if p == UIA_LocalizedControlTypePropertyId && role == Role::Heading => {
                    Value::Text(HEADING_CONTROL_TYPE.to_string())
                }
                p if p == UIA_NamePropertyId => Value::Text(w.a11y.label.clone()),
                p if p == UIA_HelpTextPropertyId => Value::Text(w.a11y.help.clone()),
                p if p == UIA_AutomationIdPropertyId => Value::Text(w.a11y.identifier.clone()),
                p if p == UIA_IsControlElementPropertyId || p == UIA_IsContentElementPropertyId => {
                    Value::Bool(!effectively_hidden(&st, id))
                }
                p if p == UIA_IsRequiredForFormPropertyId => Value::Bool(w.a11y.required),
                // Empty: UIA asks the host provider.
                _ => Value::Empty,
            }
        })?;
        Ok(value.into())
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        // SAFETY: the window is live while UIA queries its provider.
        unsafe { UiaHostProviderFromHwnd(self.of.hwnd()) }
    }
}

impl IInvokeProvider_Impl for HeadingProvider_Impl {
    fn Invoke(&self) -> Result<()> {
        // As the clickable surface's MSAA default action.
        self.of
            .with(|shared, hwnd, id| super::asked::press(shared, hwnd, id))
    }
}

/// A themed range control's provider (see the module docs).
#[implement(
    IRawElementProviderSimple,
    IRangeValueProvider,
    IValueProvider,
    Agile = false
)]
struct RangeProvider {
    of: Bound,
}

/// What a range provider reports, read from the widget.
struct RangeState {
    role: AccessibilityRole,
    value: f64,
    min: f64,
    max: f64,
    /// `AccessibilityRange`'s step.
    step: Option<f64>,
    /// Its words, where it has any.
    words: Option<String>,
    enabled: bool,
    /// Automation may set the value ([`settable`]).
    settable: bool,
    /// The user can reach it with the keyboard.
    focusable: bool,
    indeterminate: bool,
    label: String,
    help: String,
    identifier: String,
    shown: bool,
    required: bool,
}

impl RangeProvider {
    /// The widget's range state, read on the UI thread: `Err` if it is gone,
    /// `Ok(None)` if it is no range now.
    fn state(&self) -> Result<Option<RangeState>> {
        self.of.with(|shared, _, id| Ok(range_state(shared, id)))
    }
}

/// Range widget `id`'s state (on the UI thread).
fn range_state(shared: &Win32Content, id: WidgetId) -> Option<RangeState> {
    let st = shared.try_state().ok()?;
    let w = st.widgets.get(&id.0)?;
    let themed = &w.a11y.themed;
    let (min, max) = themed.limits()?;
    Some(RangeState {
        role: range_role(w.a11y.role)?,
        value: themed.current().unwrap_or(min),
        min,
        max,
        step: themed.adjustable.as_ref().map(|r| r.step),
        words: themed.words().map(str::to_owned),
        enabled: w.a11y.themed.enabled,
        settable: settable(w),
        focusable: w.focusable && w.a11y.themed.enabled,
        indeterminate: w.indeterminate,
        label: w.a11y.label.clone(),
        help: w.a11y.help.clone(),
        identifier: w.a11y.identifier.clone(),
        shown: !effectively_hidden(&st, id),
        required: w.a11y.required,
    })
}

/// Set the value of range surface `hwnd` as an assistive client asks: an
/// `AccessibilityRange`'s goes to the core as it is; a themed slider's,
/// which has none, as a press on its track.
pub(super) fn set_value(shared: &Rc<Win32Content>, hwnd: HWND, value: f64) {
    let adjustable = {
        let st = shared.state.borrow();
        let id = st.widget_ids.get(&key(hwnd)).copied();
        id.filter(|id| {
            st.widgets.get(&id.0).is_some_and(|w| {
                let themed = &w.a11y.themed;
                themed.adjustable.is_some() && themed.enabled && range_role(w.a11y.role).is_some()
            })
        })
    };
    match adjustable {
        Some(id) => shared
            .shell
            .deliver_now(Event::AccessibilityAdjusted { id, value }),
        None => press_value(shared, hwnd, value),
    }
}

/// Whether a change of `id`'s value is told now: a divider's moves with the window
/// too, which is news only to who has the focus on it.
fn told_without_focus(shared: &Win32Content, id: WidgetId, hwnd: HWND) -> bool {
    let st = shared.state.borrow();
    let role = st.widgets.get(&id.0).and_then(|w| w.a11y.role);
    // SAFETY: plain query.
    role != Some(AccessibilityRole::Separator)
        || unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() } == hwnd
}

/// Widget `id`'s `AccessibilityRange` was `was`: tell whoever listens what
/// its limits, its step and its value are now.
pub(super) fn range_changed(
    shared: &Rc<Win32Content>,
    id: WidgetId,
    was: Option<&AccessibilityRange>,
) {
    // SAFETY: plain query.
    if !unsafe { UiaClientsAreListening() }.as_bool() {
        return;
    }
    let (hwnd, now) = {
        let st = shared.state.borrow();
        let Some(w) = st.widgets.get(&id.0) else {
            return;
        };
        (w.hwnd, w.a11y.themed.adjustable.clone())
    };
    let (Some(was), Some(now)) = (was, now) else {
        return;
    };
    if !is_range(shared, hwnd) || !told_without_focus(shared, id, hwnd) {
        return;
    }
    let Some(provider) = provider(shared, hwnd, Role::Heading) else {
        return;
    };
    let raise = |property, old: VARIANT, new: VARIANT| {
        // SAFETY: a provider of this thread; UIA takes its own reference.
        let _ = unsafe { UiaRaiseAutomationPropertyChangedEvent(&provider, property, &old, &new) };
    };
    // The value last: a client that hears of it knows its limits by then.
    let large = |range: &AccessibilityRange| large_change(range.min, range.max);
    for (property, old, new) in [
        (UIA_RangeValueMinimumPropertyId, was.min, now.min),
        (UIA_RangeValueMaximumPropertyId, was.max, now.max),
        (UIA_RangeValueSmallChangePropertyId, was.step, now.step),
        (UIA_RangeValueLargeChangePropertyId, large(was), large(&now)),
        (UIA_RangeValueValuePropertyId, was.value, now.value),
    ] {
        if old != new {
            raise(property, old.into(), new.into());
        }
    }
    if was.words() != now.words() {
        let words = |range: &AccessibilityRange| text_variant(range.words().unwrap_or_default());
        raise(UIA_ValueValuePropertyId, words(was), words(&now));
    }
}

/// Set themed slider `id` to `value` as a press at that value's position
/// on its track: the thumb's centre travels from half the thumb's width
/// to the width minus that (the core's slider), so the press lands where
/// the core maps it back to `value`. One `ValueChanged`, as a click.
pub(super) fn press_value(shared: &Rc<Win32Content>, hwnd: HWND, value: f64) {
    use aluminium_core::protocol::{
        Event, NativeParent, PointerButton, PointerEvent, PointerPhase, WidgetKind,
    };
    let target = {
        let st = shared.state.borrow();
        let Some(id) = st.widget_ids.get(&key(hwnd)).copied() else {
            return;
        };
        let Some(w) = st.widgets.get(&id.0) else {
            return;
        };
        let Some((min, max)) = w.a11y.themed.limits() else {
            return;
        };
        if !w.a11y.themed.enabled || max <= min {
            return;
        }
        // The rail's parts: filled, thumb, rest.
        let parts: Vec<f32> =
            super::order::document_children(&st, NativeParent::SurfaceContent(id))
                .into_iter()
                .filter_map(|c| st.widgets.get(&c.0))
                .filter(|c| c.kind == WidgetKind::Surface)
                .map(|c| c.frame.width)
                .collect();
        let thumb = if parts.len() == 3 { parts[1] } else { 0.0 };
        let f = ((value - min) / (max - min)).clamp(0.0, 1.0) as f32;
        let x = thumb / 2.0 + f * (w.frame.width - thumb).max(1.0);
        (id, x, w.frame.height / 2.0)
    };
    let (id, x, y) = target;
    let began = super::modals::Began::now(shared);
    for phase in [PointerPhase::Down, PointerPhase::Up] {
        // The app may have opened a dialog at the first: the press ends as
        // one that is taken away.
        let phase = match began.goes_on(shared, hwnd) {
            true => phase,
            false => PointerPhase::Cancel,
        };
        let mut event = PointerEvent::new(id, phase, x, y);
        event.button = Some(PointerButton::Primary);
        event.click_count = 1;
        shared.shell.deliver_now(Event::Pointer(event));
    }
}

/// What a client is told that a large step is.
fn large_change(min: f64, max: f64) -> f64 {
    (max - min) / 10.0
}

/// The roles a range provider serves, for a surface that has limits.
fn range_role(role: Option<AccessibilityRole>) -> Option<AccessibilityRole> {
    role.filter(|r| {
        matches!(
            r,
            AccessibilityRole::Slider
                | AccessibilityRole::ProgressIndicator
                | AccessibilityRole::SpinButton
                // A split view's divider, where it has a range.
                | AccessibilityRole::Separator
        )
    })
}

/// Whether `hwnd` is a themed range control's surface, served by a range
/// provider.
pub(super) fn is_range(shared: &Win32Content, hwnd: HWND) -> bool {
    let st = shared.state.borrow();
    st.widget_ids
        .get(&key(hwnd))
        .and_then(|id| st.widgets.get(&id.0))
        .is_some_and(serves_range)
}

fn serves_range(w: &WidgetData) -> bool {
    w.kind == aluminium_core::protocol::WidgetKind::Surface
        && w.a11y.themed.limits().is_some()
        && range_role(w.a11y.role).is_some()
}

/// Whether automation may set the value, while the surface is enabled: a
/// themed slider's, or that of any surface with an `AccessibilityRange`.
pub(super) fn settable(w: &WidgetData) -> bool {
    serves_range(w)
        && (w.a11y.role == Some(AccessibilityRole::Slider) || w.a11y.themed.adjustable.is_some())
}

impl IRawElementProviderSimple_Impl for RangeProvider_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading)
    }

    fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        // An indeterminate progress bar has no value to report.
        if pattern == UIA_RangeValuePatternId && self.state()?.is_some_and(|r| !r.indeterminate) {
            let range: IRangeValueProvider = self.to_interface();
            return range.cast();
        }
        // Its words only: a client that finds both patterns reads this one.
        if pattern == UIA_ValuePatternId && self.state()?.is_some_and(|r| r.words.is_some()) {
            let value: IValueProvider = self.to_interface();
            return value.cast();
        }
        Err(windows::core::Error::empty())
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let Some(r) = self.state()? else {
            return Ok(VARIANT::default());
        };
        Ok(match property {
            p if p == UIA_ControlTypePropertyId => VARIANT::from(
                match r.role {
                    AccessibilityRole::ProgressIndicator => UIA_ProgressBarControlTypeId,
                    AccessibilityRole::SpinButton => UIA_SpinnerControlTypeId,
                    AccessibilityRole::Separator => UIA_ThumbControlTypeId,
                    _ => UIA_SliderControlTypeId,
                }
                .0,
            ),
            p if p == UIA_NamePropertyId => text_variant(&r.label),
            p if p == UIA_HelpTextPropertyId => text_variant(&r.help),
            p if p == UIA_AutomationIdPropertyId => text_variant(&r.identifier),
            p if p == UIA_IsEnabledPropertyId => VARIANT::from(r.enabled),
            // Whether it has the focus is the host provider's to say.
            p if p == UIA_IsKeyboardFocusablePropertyId => VARIANT::from(r.focusable),
            p if p == UIA_IsControlElementPropertyId || p == UIA_IsContentElementPropertyId => {
                VARIANT::from(r.shown)
            }
            // `AccessibilityRequired`: a custom provider answers for the
            // window, so the annotation in `a11y.rs` does not reach UIA.
            p if p == UIA_IsRequiredForFormPropertyId => VARIANT::from(r.required),
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        // SAFETY: the window is live while UIA queries its provider.
        unsafe { UiaHostProviderFromHwnd(self.of.hwnd()) }
    }
}

impl RangeProvider {
    /// Set the value to `value`, from the surface's own message handling.
    fn ask(&self, value: f64) -> Result<()> {
        self.of.with(move |shared, hwnd, id| {
            super::asked::ask(shared, hwnd, id, |w| {
                if !settable(w) {
                    return Err(refused(UIA_E_ELEMENTNOTENABLED));
                }
                match w.a11y.themed.limits() {
                    // (A range may have no end.)
                    Some((min, max)) if value.is_finite() && (min..=max).contains(&value) => {
                        Ok(Some(What::Value(value)))
                    }
                    _ => Err(windows::Win32::Foundation::E_INVALIDARG.into()),
                }
            })
        })
    }
}

/// The value in words. Setting it takes the number, as text.
impl IValueProvider_Impl for RangeProvider_Impl {
    fn SetValue(&self, value: &PCWSTR) -> Result<()> {
        // SAFETY: UIA passes a NUL-terminated string that outlives the call.
        let text = unsafe { value.to_string() }.unwrap_or_default();
        match text.trim().parse() {
            Ok(value) => self.ask(value),
            Err(_) => Err(windows::Win32::Foundation::E_INVALIDARG.into()),
        }
    }
    fn Value(&self) -> Result<BSTR> {
        let words = self.state()?.and_then(|r| r.words);
        Ok(BSTR::from(words.unwrap_or_default()))
    }
    fn IsReadOnly(&self) -> Result<windows::core::BOOL> {
        IRangeValueProvider_Impl::IsReadOnly(self)
    }
}

impl IRangeValueProvider_Impl for RangeProvider_Impl {
    fn SetValue(&self, value: f64) -> Result<()> {
        self.ask(value)
    }
    fn Value(&self) -> Result<f64> {
        Ok(self.state()?.map_or(0.0, |r| r.value))
    }
    fn IsReadOnly(&self) -> Result<windows::core::BOOL> {
        Ok((!self.state()?.is_some_and(|r| r.enabled && r.settable)).into())
    }
    fn Maximum(&self) -> Result<f64> {
        Ok(self.state()?.map_or(0.0, |r| r.max))
    }
    fn Minimum(&self) -> Result<f64> {
        Ok(self.state()?.map_or(0.0, |r| r.min))
    }
    fn LargeChange(&self) -> Result<f64> {
        Ok(self.state()?.map_or(0.0, |r| large_change(r.min, r.max)))
    }
    fn SmallChange(&self) -> Result<f64> {
        Ok(self
            .state()?
            .map_or(0.0, |r| r.step.unwrap_or((r.max - r.min) / 100.0)))
    }
}

/// Answer `WM_GETOBJECT` for a heading's or a themed range control's
/// window: its provider for UIA's root-object request, `None` for any
/// other object.
pub(super) fn get_object(
    shared: &Rc<Win32Content>,
    hwnd: HWND,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    root_object(shared, hwnd, wparam, lparam, Role::Heading)
}

/// Answer `WM_GETOBJECT` for a web view's host window: a provider with
/// the Document control type for UIA's root-object request.
pub(super) fn get_web_area_object(
    shared: &Rc<Win32Content>,
    hwnd: HWND,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    root_object(shared, hwnd, wparam, lparam, Role::WebArea)
}

fn root_object(
    shared: &Rc<Win32Content>,
    hwnd: HWND,
    wparam: WPARAM,
    lparam: LPARAM,
    role: Role,
) -> Option<LRESULT> {
    if lparam.0 as i32 != UiaRootObjectId {
        return None;
    }
    let provider = provider(shared, hwnd, role)?;
    // SAFETY: the documented reply to WM_GETOBJECT for UiaRootObjectId.
    Some(unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, &provider) })
}

/// The provider for a heading's, a themed range control's or a web
/// view's window. Each call reads the widget on the UI thread
/// (`ui_thread.rs`): in a single-threaded apartment COM brings it there
/// (`ProviderOptions_UseComThreading`), in the multithreaded one it is
/// sent there. `None`: the window is no widget's.
pub(super) fn provider(
    shared: &Rc<Win32Content>,
    hwnd: HWND,
    role: Role,
) -> Option<IRawElementProviderSimple> {
    let of = Bound::at(shared, hwnd)?;
    Some(if role == Role::Heading && is_range(shared, hwnd) {
        RangeProvider { of }.into()
    } else {
        HeadingProvider { of, role }.into()
    })
}

/// `SetValue` on range surface `hwnd`'s provider, for the test driver.
pub(super) fn set_range_value(shared: &Rc<Win32Content>, hwnd: HWND, value: f64) -> Result<()> {
    if !is_range(shared, hwnd) {
        return Err(gone());
    }
    let range: IRangeValueProvider = provider(shared, hwnd, Role::Heading)
        .ok_or_else(gone)?
        .cast()?;
    // SAFETY: a call on a provider of this thread.
    unsafe { range.SetValue(value) }
}

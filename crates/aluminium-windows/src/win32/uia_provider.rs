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
    UIA_RangeValuePatternId, UIA_RangeValueValuePropertyId, UIA_SliderControlTypeId,
    UIA_SpinnerControlTypeId, UIA_TextControlTypeId, UIA_ValuePatternId, UIA_ValueValuePropertyId,
    UiaClientsAreListening, UiaHostProviderFromHwnd, UiaRaiseAutomationPropertyChangedEvent,
    UiaReturnRawElementProvider, UiaRootObjectId, UIA_E_ELEMENTNOTENABLED, UIA_PATTERN_ID,
    UIA_PROPERTY_ID,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use super::a11y::{effectively_hidden, HEADING_CONTROL_TYPE};
use super::state::Shared;
use super::ui_thread::{on_ui, session_ref, SessionRef};
use super::util::key;

/// The heading provider. It holds plain data; each call reads the widget
/// on the UI thread (`ui_thread.rs`), whichever thread COM calls it on.
#[implement(IRawElementProviderSimple, IInvokeProvider, Agile = false)]
struct HeadingProvider {
    /// The heading's window.
    hwnd: isize,
    session: SessionRef,
    /// What the window is: a heading, or a web view's host.
    role: Role,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Role {
    Heading,
    WebArea,
}

impl HeadingProvider {
    fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut _)
    }

    /// Read the widget's current state on the UI thread: `Err` if the
    /// window or the session is gone, `Ok(None)` if the window has no
    /// widget.
    fn with_widget<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Shared, WidgetId) -> T + Send + 'static,
    ) -> Result<Option<T>> {
        let hwnd = self.hwnd;
        on_ui(self.session, self.hwnd(), move |shared| {
            let id = shared
                .state
                .try_borrow()
                .ok()?
                .content
                .widget_ids
                .get(&key(HWND(hwnd as *mut _)))
                .copied()?;
            Some(f(shared, id))
        })
        .ok_or_else(gone)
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
            Value::Text(v) => text(&v),
        }
    }
}

pub(super) fn text(s: &str) -> VARIANT {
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
                    .content
                    .widgets
                    .get(&id.0)
                    .is_some_and(|w| w.clickable)
            })?
            .unwrap_or(false);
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
            let Some(w) = st.content.widgets.get(&id.0) else {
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
        Ok(value.unwrap_or(Value::Empty).into())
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

/// A themed range control's provider (see the module docs).
#[implement(
    IRawElementProviderSimple,
    IRangeValueProvider,
    IValueProvider,
    Agile = false
)]
struct RangeProvider {
    hwnd: isize,
    session: SessionRef,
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
    /// The user may change it now (`set_aside::may_change`).
    reachable: bool,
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
    fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut _)
    }

    /// The widget's range state, read on the UI thread: `Err` if the
    /// window or the session is gone, `Ok(None)` if it is no range now.
    fn state(&self) -> Result<Option<RangeState>> {
        let hwnd = self.hwnd;
        on_ui(self.session, self.hwnd(), move |shared| {
            range_state(shared, HWND(hwnd as *mut _))
        })
        .ok_or_else(gone)
    }
}

/// Range widget `hwnd`'s state (on the UI thread).
fn range_state(shared: &Shared, hwnd: HWND) -> Option<RangeState> {
    let st = shared.state.try_borrow().ok()?;
    let id = *st.content.widget_ids.get(&key(hwnd))?;
    let w = st.content.widgets.get(&id.0)?;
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
        reachable: super::set_aside::may_change(shared, hwnd),
        focusable: w.focusable && w.a11y.themed.enabled,
        indeterminate: w.indeterminate,
        label: w.a11y.label.clone(),
        help: w.a11y.help.clone(),
        identifier: w.a11y.identifier.clone(),
        shown: !effectively_hidden(&st, id),
        required: w.a11y.required,
    })
}

/// The message a range provider posts to its slider's window to set its
/// value (`WPARAM`: the value's `f64` bits).
pub(super) fn set_value_message() -> u32 {
    static ID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *ID.get_or_init(|| {
        // SAFETY: a static NUL-terminated name.
        let id = unsafe {
            windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW(windows::core::w!(
                "Aluminium.RangeSetValue"
            ))
        };
        if id == 0 {
            windows::Win32::UI::WindowsAndMessaging::WM_NULL
        } else {
            id
        }
    })
}

/// Set the value of range surface `hwnd` as an assistive client asks: an
/// `AccessibilityRange`'s goes to the core as it is; a themed slider's,
/// which has none, as a press on its track.
pub(super) fn set_value(shared: &Rc<Shared>, hwnd: HWND, value: f64) {
    let adjustable = {
        let st = shared.state.borrow();
        let id = st.content.widget_ids.get(&key(hwnd)).copied();
        id.filter(|id| {
            st.content.widgets.get(&id.0).is_some_and(|w| {
                let themed = &w.a11y.themed;
                themed.adjustable.is_some() && themed.enabled && range_role(w.a11y.role).is_some()
            })
        })
    };
    match adjustable {
        Some(id) => {
            super::dispatch::dispatch_event(shared, Event::AccessibilityAdjusted { id, value })
        }
        None => press_value(shared, hwnd, value),
    }
}

/// Widget `id`'s `AccessibilityRange` was `was`: tell whoever listens what
/// its value is now.
pub(super) fn range_changed(shared: &Rc<Shared>, id: WidgetId, was: Option<&AccessibilityRange>) {
    // SAFETY: plain query.
    if !unsafe { UiaClientsAreListening() }.as_bool() {
        return;
    }
    let (hwnd, now) = {
        let st = shared.state.borrow();
        let Some(w) = st.content.widgets.get(&id.0) else {
            return;
        };
        (w.hwnd, w.a11y.themed.adjustable.clone())
    };
    let (Some(was), Some(now)) = (was, now) else {
        return;
    };
    if !is_range(shared, hwnd) {
        return;
    }
    let provider = provider(shared, hwnd, Role::Heading);
    let raise = |property, old: VARIANT, new: VARIANT| {
        // SAFETY: a provider of this thread; UIA takes its own reference.
        let _ = unsafe { UiaRaiseAutomationPropertyChangedEvent(&provider, property, &old, &new) };
    };
    if was.value != now.value {
        raise(
            UIA_RangeValueValuePropertyId,
            was.value.into(),
            now.value.into(),
        );
    }
    if was.words() != now.words() {
        let words = |range: &AccessibilityRange| text(range.words().unwrap_or_default());
        raise(UIA_ValueValuePropertyId, words(was), words(&now));
    }
}

/// Set themed slider `id` to `value` as a press at that value's position
/// on its track: the thumb's centre travels from half the thumb's width
/// to the width minus that (the core's slider), so the press lands where
/// the core maps it back to `value`. One `ValueChanged`, as a click.
pub(super) fn press_value(shared: &Rc<Shared>, hwnd: HWND, value: f64) {
    use aluminium_core::protocol::{
        Event, NativeParent, PointerButton, PointerEvent, PointerPhase, WidgetKind,
    };
    let target = {
        let st = shared.state.borrow();
        let Some(id) = st.content.widget_ids.get(&key(hwnd)).copied() else {
            return;
        };
        let Some(w) = st.content.widgets.get(&id.0) else {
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
                .filter_map(|c| st.content.widgets.get(&c.0))
                .filter(|c| c.kind == WidgetKind::Surface)
                .map(|c| c.frame.width)
                .collect();
        let thumb = if parts.len() == 3 { parts[1] } else { 0.0 };
        let f = ((value - min) / (max - min)).clamp(0.0, 1.0) as f32;
        let x = thumb / 2.0 + f * (w.frame.width - thumb).max(1.0);
        (id, x, w.frame.height / 2.0)
    };
    let (id, x, y) = target;
    let began = super::set_aside::Began::now(shared);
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
        super::dispatch::dispatch_event(shared, Event::Pointer(event));
    }
}

/// The roles a range provider serves.
fn range_role(role: Option<AccessibilityRole>) -> Option<AccessibilityRole> {
    role.filter(|r| {
        matches!(
            r,
            AccessibilityRole::Slider
                | AccessibilityRole::ProgressIndicator
                | AccessibilityRole::SpinButton
        )
    })
}

/// Whether `hwnd` is a themed range control's surface, served by a range
/// provider.
pub(super) fn is_range(shared: &Shared, hwnd: HWND) -> bool {
    let st = shared.state.borrow();
    st.content
        .widget_ids
        .get(&key(hwnd))
        .and_then(|id| st.content.widgets.get(&id.0))
        .is_some_and(|w| {
            w.kind == aluminium_core::protocol::WidgetKind::Surface
                && w.a11y.themed.limits().is_some()
                && range_role(w.a11y.role).is_some()
        })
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
                    _ => UIA_SliderControlTypeId,
                }
                .0,
            ),
            p if p == UIA_NamePropertyId => text(&r.label),
            p if p == UIA_HelpTextPropertyId => text(&r.help),
            p if p == UIA_AutomationIdPropertyId => text(&r.identifier),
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
        unsafe { UiaHostProviderFromHwnd(self.hwnd()) }
    }
}

impl RangeProvider {
    /// Whether automation may set the value: an enabled themed slider, or
    /// any enabled surface with an `AccessibilityRange`.
    fn writable(r: &RangeState) -> bool {
        r.enabled && (r.role == AccessibilityRole::Slider || r.step.is_some())
    }

    /// Set the value to `value`, from the surface's own message handling.
    fn ask(&self, value: f64) -> Result<()> {
        let Some(r) = self.state()? else {
            return Err(windows::Win32::Foundation::E_FAIL.into());
        };
        // Behind an alert or a dialog the message would be dropped: say so.
        if !Self::writable(&r) || !r.reachable {
            return Err(windows::core::HRESULT(UIA_E_ELEMENTNOTENABLED as i32).into());
        }
        if !value.is_finite() || value < r.min || value > r.max {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        }
        // SAFETY: posting to the surface's window.
        unsafe {
            PostMessageW(
                Some(self.hwnd()),
                set_value_message(),
                WPARAM(value.to_bits() as usize),
                LPARAM(0),
            )
        }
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
        Ok((!self.state()?.is_some_and(|r| RangeProvider::writable(&r))).into())
    }
    fn Maximum(&self) -> Result<f64> {
        Ok(self.state()?.map_or(0.0, |r| r.max))
    }
    fn Minimum(&self) -> Result<f64> {
        Ok(self.state()?.map_or(0.0, |r| r.min))
    }
    fn LargeChange(&self) -> Result<f64> {
        Ok(self.state()?.map_or(0.0, |r| (r.max - r.min) / 10.0))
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
    let provider = provider(shared, hwnd, role);
    // SAFETY: the documented reply to WM_GETOBJECT for UiaRootObjectId.
    Some(unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, &provider) })
}

/// The provider for a heading's, a themed range control's or a web
/// view's window. Each call reads the widget on the UI thread
/// (`ui_thread.rs`): in a single-threaded apartment COM brings it there
/// (`ProviderOptions_UseComThreading`), in the multithreaded one it is
/// sent there.
pub(super) fn provider(shared: &Rc<Shared>, hwnd: HWND, role: Role) -> IRawElementProviderSimple {
    if role == Role::Heading && is_range(shared, hwnd) {
        RangeProvider {
            hwnd: hwnd.0 as isize,
            session: session_ref(shared),
        }
        .into()
    } else {
        HeadingProvider {
            hwnd: hwnd.0 as isize,
            session: session_ref(shared),
            role,
        }
        .into()
    }
}

/// `SetValue` on range surface `hwnd`'s provider, for the test driver.
pub(super) fn set_range_value(shared: &Rc<Shared>, hwnd: HWND, value: f64) -> Result<()> {
    if !is_range(shared, hwnd) {
        return Err(gone());
    }
    let range: IRangeValueProvider = provider(shared, hwnd, Role::Heading).cast()?;
    // SAFETY: a call on a provider of this thread.
    unsafe { range.SetValue(value) }
}

/// Release what UIA holds for `hwnd`'s provider; call as the window is
/// destroyed.
pub(super) fn disconnect(hwnd: HWND) {
    // SAFETY: the documented release, with no provider.
    unsafe {
        UiaReturnRawElementProvider(hwnd, WPARAM(0), LPARAM(0), None);
    }
}

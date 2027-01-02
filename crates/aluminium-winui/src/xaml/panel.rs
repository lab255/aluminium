//! A panel of ours: it places its parts itself, in the layout pass that gives
//! it its size, and speaks to assistive technology.
//!
//! XAML's own panels do neither: their size is told after the layout, and
//! they have no place in the accessibility tree.
#![allow(non_snake_case)]

mod patterns;
mod reading;

use std::rc::Rc;

use aluminium_core::protocol::{AccessibilityAction, AccessibilityRole};
use windows_collections::{IIterable, IVector, IVectorView};
use windows_core::{implement_decl, IInspectable, Interface, Ref, HRESULT, HSTRING};

use super::compose::{composed, Base};
use super::local::OneThread;
use super::usable::stood_for;
use super::Result;
use crate::bindings::*;
use crate::kinds::states::{Limits, Said};

pub(crate) use patterns::{
    known_peer, tell, tell_chosen, tell_options, tell_selected, Part, INVALID_ARGUMENT,
    INVALID_OPERATION,
};
pub(crate) use reading::{tell_text, Ends, Go, Reads, Text, Way, GONE};

/// `UIA_E_ELEMENTNOTENABLED`.
pub(crate) const NOT_ENABLED: HRESULT = HRESULT(0x8004_0200_u32 as i32);

/// What the panel is there for. XAML asks from inside its layout and its
/// answers to assistive technology, so none of these may run the app.
pub(crate) trait Parts {
    /// Place every part of `panel`, which has this size now.
    fn arrange(&self, panel: &UIElementCollection, size: Size) -> Result<()>;
    fn role(&self) -> AccessibilityRole;
    /// Whether it is in the tree users go through, called `name`. What is in
    /// it is there in its place if not.
    fn is_exposed(&self, name: &str) -> bool;
    /// Whether it can be pressed.
    fn is_pressable(&self) -> bool;
    /// Not while a dialog is over its window, either.
    fn is_enabled(&self) -> bool;
    /// Assistive technology presses it.
    fn press(&self);
    /// Assistive technology asks for `action`, which [`said`](Self::said) offers.
    fn act(&self, _action: AccessibilityAction) {}
    /// What has the focus in its place: the list, of a row.
    fn list(&self) -> Option<UIElement> {
        None
    }
    /// What it says of its state in the role it has.
    fn said(&self) -> Said {
        Said::default()
    }
    /// Assistive technology asks for `value`, which is in `range`. `false`: it
    /// cannot be done now.
    fn set_value(&self, _range: &Limits, _value: f64) -> bool {
        false
    }
    /// The panels in it that draw its options, and which is chosen: of a group
    /// of radio buttons.
    fn options(&self) -> Vec<UIElement> {
        Vec::new()
    }
    fn chosen(&self) -> usize {
        0
    }
    /// The option that it draws itself, of the group it is in.
    fn option(&self) -> Option<Part> {
        None
    }

    /// The text that it draws itself, to read and to scroll.
    fn reads(&self) -> Option<Rc<dyn Reads>> {
        None
    }

    /// Its own peer, in place of the one that says all of the above.
    fn peer(&self, _owner: &FrameworkElement) -> Option<Result<AutomationPeer>> {
        None
    }

    /// What it is a part of, which has no element itself: what is in the panel is in
    /// that, and of the panel nobody hears.
    fn stands_for(&self) -> Option<AutomationPeer> {
        None
    }

    /// What is in it is somewhere else in the tree, and not here too.
    fn is_elsewhere(&self) -> bool {
        false
    }

    fn is_radio(&self) -> bool {
        self.role() == AccessibilityRole::RadioButton
    }
}

implement_decl! {
    #[compose]
    impl OurPanel as OurPanel_Impl: [IFrameworkElementOverrides, IUIElementOverrides]
}

struct OurPanel {
    base: Base,
    parts: OneThread<Rc<dyn Parts>>,
}

pub(crate) fn make(parts: Rc<dyn Parts>) -> Result<Panel> {
    let base = Base::new();
    let panel = OurPanel {
        base: base.clone(),
        parts: OneThread::new(parts),
    };
    composed(panel, &base, Panel::compose)
}

impl OurPanel {
    fn base<T: Interface>(&self) -> Result<T> {
        // SAFETY: called from the object's own methods only.
        unsafe { self.base.get() }
    }
}

impl IFrameworkElementOverrides_Impl for OurPanel_Impl {
    fn MeasureOverride(&self, availableSize: &Size) -> Result<Size> {
        for part in &*self.base::<IPanel>()?.Children()? {
            part.cast::<IUIElement>()?.Measure(*availableSize)?;
        }
        // The core says how large it is.
        Ok(Size::default())
    }

    fn ArrangeOverride(&self, finalSize: &Size) -> Result<Size> {
        let parts = self.base::<IPanel>()?.Children()?;
        self.parts.get().arrange(&parts, *finalSize)?;
        Ok(*finalSize)
    }

    fn OnApplyTemplate(&self) -> Result<()> {
        self.base::<IFrameworkElementOverrides>()?.OnApplyTemplate()
    }

    fn GoToElementStateCore(&self, stateName: &HSTRING, useTransitions: bool) -> Result<bool> {
        self.base::<IFrameworkElementOverrides>()?
            .GoToElementStateCore(&stateName.to_string_lossy(), useTransitions)
    }
}

impl IUIElementOverrides_Impl for OurPanel_Impl {
    fn OnCreateAutomationPeer(&self) -> Result<AutomationPeer> {
        let owner = self.base::<FrameworkElement>()?;
        if let Some(own) = self.parts.get().peer(&owner) {
            return own;
        }
        let base = Base::new();
        let peer = Peer {
            base: base.clone(),
            parts: OneThread::new(self.parts.get().clone()),
        };
        let peer: AutomationPeer = composed(peer, &base, |peer| {
            FrameworkElementAutomationPeer::CreateInstanceWithOwner_compose(&owner, peer)
        })?
        .cast()?;
        if let Some(other) = self.parts.get().stands_for() {
            peer.cast::<IAutomationPeer>()?.SetEventsSource(&other)?;
        }
        Ok(peer)
    }

    fn OnDisconnectVisualChildren(&self) -> Result<()> {
        self.base::<IUIElementOverrides>()?
            .OnDisconnectVisualChildren()
    }

    fn FindSubElementsForTouchTargeting(
        &self,
        point: &Point,
        boundingRect: &Rect,
    ) -> Result<IIterable<IIterable<Point>>> {
        self.base::<IUIElementOverrides>()?
            .FindSubElementsForTouchTargeting(*point, *boundingRect)
    }

    fn GetChildrenInTabFocusOrder(&self) -> Result<IIterable<DependencyObject>> {
        self.base::<IUIElementOverrides>()?
            .GetChildrenInTabFocusOrder()
    }

    fn OnKeyboardAcceleratorInvoked(
        &self,
        args: Ref<KeyboardAcceleratorInvokedEventArgs>,
    ) -> Result<()> {
        self.base::<IUIElementOverrides>()?
            .OnKeyboardAcceleratorInvoked(args.ok()?)
    }

    fn OnProcessKeyboardAccelerators(
        &self,
        args: Ref<ProcessKeyboardAcceleratorEventArgs>,
    ) -> Result<()> {
        self.base::<IUIElementOverrides>()?
            .OnProcessKeyboardAccelerators(args.ok()?)
    }

    fn OnBringIntoViewRequested(&self, e: Ref<BringIntoViewRequestedEventArgs>) -> Result<()> {
        self.base::<IUIElementOverrides>()?
            .OnBringIntoViewRequested(e.ok()?)
    }

    fn PopulatePropertyInfoOverride(
        &self,
        propertyName: &HSTRING,
        animationPropertyInfo: Ref<AnimationPropertyInfo>,
    ) -> Result<()> {
        self.base::<IUIElementOverrides>()?
            .PopulatePropertyInfoOverride(
                &propertyName.to_string_lossy(),
                animationPropertyInfo.ok()?,
            )
    }
}

implement_decl! {
    #[compose]
    impl Peer as Peer_Impl: [
        IAutomationPeerOverrides,
        IInvokeProvider,
        IToggleProvider,
        ISelectionProvider,
        ISelectionItemProvider,
        IRangeValueProvider,
        IValueProvider,
        ITextProvider,
        IScrollProvider,
    ]
}

struct Peer {
    base: Base,
    parts: OneThread<Rc<dyn Parts>>,
}

impl Peer {
    fn base(&self) -> Result<IAutomationPeerOverrides> {
        // SAFETY: called from the object's own methods only.
        unsafe { self.base.get() }
    }

    /// The name the app gave.
    fn given_name(&self) -> Result<String> {
        self.base()?.GetNameCore()
    }

    /// Asked of the base each time: an element and its peer that hold each
    /// other would stay for good.
    fn owner(&self) -> Result<DependencyObject> {
        // SAFETY: called from the object's own methods only.
        let peer = unsafe { self.base.get::<IFrameworkElementAutomationPeer>() }?;
        peer.Owner()?.cast()
    }

    fn is_exposed(&self) -> Result<bool> {
        Ok(self.parts.get().is_exposed(&self.given_name()?))
    }

    /// An option also asks the group it is in.
    fn is_enabled(&self) -> bool {
        let parts = self.parts.get();
        parts.is_enabled() && parts.option().is_none_or(|option| option.is_enabled)
    }

    /// The chosen option of this group.
    fn chosen(&self) -> Result<Option<AutomationPeer>> {
        let parts = self.parts.get();
        let options = parts.options();
        (options.get(parts.chosen()))
            .map(FrameworkElementAutomationPeer::CreatePeerForElement)
            .transpose()
    }
}

impl IInvokeProvider_Impl for Peer_Impl {
    fn Invoke(&self) -> Result<()> {
        if !self.is_enabled() {
            return Err(NOT_ENABLED.into());
        }
        self.parts.get().press();
        Ok(())
    }
}

/// What a control is called by that the app has not named: the text in it.
fn text_inside(of: &DependencyObject, texts: &mut Vec<String>) -> Result<()> {
    for i in 0..VisualTreeHelper::GetChildrenCount(of)? {
        let child = VisualTreeHelper::GetChild(of, i)?;
        if child.cast::<IUIElement>()?.Visibility()? != Visibility::Visible
            || AutomationProperties::GetAccessibilityView(&child)? == AccessibilityView::Raw
        {
            continue;
        }
        match child.cast::<ITextBlock>() {
            Ok(text) => texts.extend(Some(text.Text()?).filter(|text| !text.is_empty())),
            Err(_) => text_inside(&child, texts)?,
        }
    }
    Ok(())
}

/// UI Automation's type for a role, and its name where the type has another
/// one: UI Automation knows no switch, heading, log or status.
pub(crate) fn control_type(
    role: AccessibilityRole,
) -> (AutomationControlType, Option<&'static str>) {
    use AccessibilityRole as R;
    use AutomationControlType as T;
    match role {
        R::Text => (T::Text, None),
        R::Heading => (T::Text, Some("heading")),
        R::Button | R::Cell | R::ColorWell => (T::Button, None),
        R::Link => (T::Hyperlink, None),
        R::Checkbox => (T::CheckBox, None),
        R::Switch => (T::CheckBox, Some("toggle switch")),
        R::RadioButton => (T::RadioButton, None),
        R::Slider => (T::Slider, None),
        R::ProgressIndicator => (T::ProgressBar, None),
        R::PopUpButton => (T::ComboBox, None),
        R::TextField | R::SecureTextField | R::TextArea => (T::Edit, None),
        R::Log => (T::Edit, Some("log")),
        R::Terminal => (T::Document, Some("terminal")),
        R::SpinButton => (T::Spinner, None),
        R::Image => (T::Image, None),
        R::ScrollArea => (T::Pane, None),
        R::Separator => (T::Separator, None),
        R::List => (T::List, None),
        R::ListItem => (T::ListItem, None),
        R::WebArea => (T::Document, None),
        R::Status => (T::Group, Some("status")),
        _ => (T::Group, None),
    }
}

/// Whether a pressable part with this role is one thing, called by the text
/// in it. The text in a group, or in a control made of several, is theirs.
fn is_named_by_its_text(role: AccessibilityRole) -> bool {
    use AccessibilityRole as R;
    matches!(
        role,
        R::Button | R::Link | R::Checkbox | R::Switch | R::RadioButton | R::Cell | R::ListItem
    )
}

impl IAutomationPeerOverrides_Impl for Peer_Impl {
    fn GetPatternCore(&self, patternInterface: PatternInterface) -> Result<IInspectable> {
        match self.pattern(patternInterface) {
            Some(pattern) => pattern,
            None => self.base()?.GetPatternCore(patternInterface),
        }
    }

    fn GetAutomationControlTypeCore(&self) -> Result<AutomationControlType> {
        let parts = self.parts.get();
        Ok(match parts.option() {
            Some(_) => AutomationControlType::RadioButton,
            None if parts.role() == AccessibilityRole::Separator
                && parts.said().range.is_some() =>
            {
                AutomationControlType::Thumb
            }
            None => control_type(parts.role()).0,
        })
    }

    fn GetLocalizedControlTypeCore(&self) -> Result<HSTRING> {
        let parts = self.parts.get();
        match control_type(parts.role()).1 {
            Some(name) if parts.option().is_none() => Ok(name.into()),
            _ => (self.base()?.GetLocalizedControlTypeCore()).map(Into::into),
        }
    }

    fn GetClassNameCore(&self) -> Result<HSTRING> {
        Ok("Aluminium.Surface".into())
    }

    fn GetNameCore(&self) -> Result<HSTRING> {
        let name = self.given_name()?;
        let parts = self.parts.get();
        if let Some(option) = parts.option() {
            return Ok(option.name.into());
        }
        if !name.is_empty() || !parts.is_pressable() || !is_named_by_its_text(parts.role()) {
            return Ok(name.into());
        }
        let mut texts = Vec::new();
        text_inside(&self.owner()?, &mut texts)?;
        Ok(texts.join(" ").into())
    }

    /// What is hidden from assistive technology hides what is in it.
    fn GetChildrenCore(&self) -> Result<IVector<AutomationPeer>> {
        if AutomationProperties::GetAccessibilityView(&self.owner()?)? == AccessibilityView::Raw {
            return Ok(Vec::new().into());
        }
        if self.parts.get().is_elsewhere() {
            return Ok(Vec::new().into());
        }
        let options = self.parts.get().options();
        if !options.is_empty() {
            let peers: Result<Vec<_>> = (options.iter())
                .map(FrameworkElementAutomationPeer::CreatePeerForElement)
                .map(|peer| peer.map(Some))
                .collect();
            return Ok(peers?.into());
        }
        stood_for(self.base()?.GetChildrenCore()?)
    }

    fn IsContentElementCore(&self) -> Result<bool> {
        // The panel of an option is hidden by itself, as a part of the group.
        Ok(self.parts.get().option().is_some()
            || self.is_exposed()? && self.base()?.IsContentElementCore()?)
    }

    fn IsControlElementCore(&self) -> Result<bool> {
        // The panel of an option is hidden by itself, as a part of the group.
        Ok(self.parts.get().option().is_some()
            || self.is_exposed()? && self.base()?.IsControlElementCore()?)
    }

    fn GetLiveSettingCore(&self) -> Result<AutomationLiveSetting> {
        match self.parts.get().role() {
            AccessibilityRole::Status => Ok(AutomationLiveSetting::Polite),
            _ => self.base()?.GetLiveSettingCore(),
        }
    }

    fn GetAcceleratorKeyCore(&self) -> Result<HSTRING> {
        self.base()?.GetAcceleratorKeyCore().map(Into::into)
    }

    fn GetAccessKeyCore(&self) -> Result<HSTRING> {
        self.base()?.GetAccessKeyCore().map(Into::into)
    }

    fn GetAutomationIdCore(&self) -> Result<HSTRING> {
        self.base()?.GetAutomationIdCore().map(Into::into)
    }

    fn GetBoundingRectangleCore(&self) -> Result<Rect> {
        self.base()?.GetBoundingRectangleCore()
    }

    fn NavigateCore(&self, direction: AutomationNavigationDirection) -> Result<IInspectable> {
        self.base()?.NavigateCore(direction)
    }

    fn GetClickablePointCore(&self) -> Result<Point> {
        self.base()?.GetClickablePointCore()
    }

    fn GetHelpTextCore(&self) -> Result<HSTRING> {
        self.base()?.GetHelpTextCore().map(Into::into)
    }

    fn GetItemStatusCore(&self) -> Result<HSTRING> {
        self.base()?.GetItemStatusCore().map(Into::into)
    }

    fn GetItemTypeCore(&self) -> Result<HSTRING> {
        self.base()?.GetItemTypeCore().map(Into::into)
    }

    fn GetLabeledByCore(&self) -> Result<AutomationPeer> {
        self.base()?.GetLabeledByCore()
    }

    fn GetOrientationCore(&self) -> Result<AutomationOrientation> {
        self.base()?.GetOrientationCore()
    }

    fn HasKeyboardFocusCore(&self) -> Result<bool> {
        match self.parts.get().option() {
            Some(option) => {
                let state = option.group.cast::<IUIElement>()?.FocusState()?;
                Ok(option.is_chosen && state != FocusState::Unfocused)
            }
            None => self.base()?.HasKeyboardFocusCore(),
        }
    }

    fn IsEnabledCore(&self) -> Result<bool> {
        Ok(self.is_enabled() && self.base()?.IsEnabledCore()?)
    }

    fn IsKeyboardFocusableCore(&self) -> Result<bool> {
        match self.parts.get().option() {
            Some(option) => option.group.cast::<IUIElement>()?.IsTabStop(),
            None => self.base()?.IsKeyboardFocusableCore(),
        }
    }

    fn IsOffscreenCore(&self) -> Result<bool> {
        self.base()?.IsOffscreenCore()
    }

    fn IsPasswordCore(&self) -> Result<bool> {
        self.base()?.IsPasswordCore()
    }

    fn IsRequiredForFormCore(&self) -> Result<bool> {
        self.base()?.IsRequiredForFormCore()
    }

    fn SetFocusCore(&self) -> Result<()> {
        match self.parts.get().option() {
            Some(option) => {
                let group = option.group.cast::<IUIElement>()?;
                group.Focus(FocusState::Programmatic).map(|_| ())
            }
            None => match self.parts.get().list() {
                Some(_) if !self.is_enabled() => Err(NOT_ENABLED.into()),
                Some(list) => {
                    let list = list.cast::<IUIElement>()?;
                    list.Focus(FocusState::Programmatic).map(|_| ())
                }
                None => self.base()?.SetFocusCore(),
            },
        }
    }

    fn GetPeerFromPointCore(&self, point: &Point) -> Result<AutomationPeer> {
        self.base()?.GetPeerFromPointCore(*point)
    }

    fn GetElementFromPointCore(&self, pointInWindowCoordinates: &Point) -> Result<IInspectable> {
        self.base()?
            .GetElementFromPointCore(*pointInWindowCoordinates)
    }

    fn GetFocusedElementCore(&self) -> Result<IInspectable> {
        match self.chosen()? {
            Some(option) => option.cast(),
            None => self.base()?.GetFocusedElementCore(),
        }
    }

    fn ShowContextMenuCore(&self) -> Result<()> {
        self.base()?.ShowContextMenuCore()
    }

    fn GetControlledPeersCore(&self) -> Result<IVectorView<AutomationPeer>> {
        self.base()?.GetControlledPeersCore()
    }

    fn GetAnnotationsCore(&self) -> Result<IVector<AutomationPeerAnnotation>> {
        self.base()?.GetAnnotationsCore()
    }

    fn GetPositionInSetCore(&self) -> Result<i32> {
        match self.parts.get().option() {
            Some(option) => Ok(option.place.0 as i32),
            None => self.base()?.GetPositionInSetCore(),
        }
    }

    fn GetSizeOfSetCore(&self) -> Result<i32> {
        match self.parts.get().option() {
            Some(option) => Ok(option.place.1 as i32),
            None => self.base()?.GetSizeOfSetCore(),
        }
    }

    fn GetLevelCore(&self) -> Result<i32> {
        self.base()?.GetLevelCore()
    }

    fn GetLandmarkTypeCore(&self) -> Result<AutomationLandmarkType> {
        self.base()?.GetLandmarkTypeCore()
    }

    fn GetLocalizedLandmarkTypeCore(&self) -> Result<HSTRING> {
        self.base()?.GetLocalizedLandmarkTypeCore().map(Into::into)
    }

    fn IsPeripheralCore(&self) -> Result<bool> {
        self.base()?.IsPeripheralCore()
    }

    fn IsDataValidForFormCore(&self) -> Result<bool> {
        self.base()?.IsDataValidForFormCore()
    }

    fn GetFullDescriptionCore(&self) -> Result<HSTRING> {
        self.base()?.GetFullDescriptionCore().map(Into::into)
    }

    fn GetDescribedByCore(&self) -> Result<IIterable<AutomationPeer>> {
        self.base()?.GetDescribedByCore()
    }

    fn GetFlowsToCore(&self) -> Result<IIterable<AutomationPeer>> {
        self.base()?.GetFlowsToCore()
    }

    fn GetFlowsFromCore(&self) -> Result<IIterable<AutomationPeer>> {
        self.base()?.GetFlowsFromCore()
    }

    fn GetCultureCore(&self) -> Result<i32> {
        self.base()?.GetCultureCore()
    }

    fn GetHeadingLevelCore(&self) -> Result<AutomationHeadingLevel> {
        self.base()?.GetHeadingLevelCore()
    }

    fn IsDialogCore(&self) -> Result<bool> {
        self.base()?.IsDialogCore()
    }
}

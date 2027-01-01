//! What assistive technology can do with a panel of ours beside pressing it:
//! the patterns of UI Automation for its state, and what is told as that
//! changes.
#![allow(non_snake_case)]

use aluminium_core::protocol::{AccessibilityAction, AccessibilityActions};
use windows_core::{IInspectable, IUnknownImpl, Interface, Param, HRESULT, HSTRING};
use windows_reference::IReference;

use super::reading::read;
use super::{Peer, Peer_Impl, NOT_ENABLED};
use crate::bindings::*;
use crate::kinds::states::{Said, Toggle};
use crate::xaml::others::{for_others, raise, raise_children};
use crate::xaml::{boxed, Result};

/// `UIA_E_INVALIDOPERATION`.
pub(crate) const INVALID_OPERATION: HRESULT = HRESULT(0x8013_1509_u32 as i32);
pub(crate) const INVALID_ARGUMENT: HRESULT = HRESULT(0x8007_0057_u32 as i32);

/// The option of a group that a panel draws: an element of its own, as a
/// radio button is, though the group has the focus and the keys.
pub(crate) struct Part {
    pub name: String,
    /// Its place among the group's, from 1, and how many they are.
    pub place: (usize, usize),
    pub is_chosen: bool,
    pub is_enabled: bool,
    pub group: UIElement,
}

impl Peer {
    fn said(&self) -> Said {
        self.parts.get().said()
    }

    /// Do `what`, if the user could.
    pub(super) fn if_enabled(&self, what: impl FnOnce() -> Result<()>) -> Result<()> {
        match self.is_enabled() {
            true => what(),
            false => Err(NOT_ENABLED.into()),
        }
    }

    fn set_value(&self, value: f64) -> Result<()> {
        self.if_enabled(|| {
            let Some(range) = self.said().range.filter(|range| range.is_writable) else {
                return Err(INVALID_OPERATION.into());
            };
            if !range.has(value) {
                return Err(INVALID_ARGUMENT.into());
            }
            match self.parts.get().set_value(&range, value) {
                true => Ok(()),
                false => Err(INVALID_OPERATION.into()),
            }
        })
    }
}

impl Peer_Impl {
    /// The pattern `of` of this panel now.
    pub(super) fn pattern(&self, of: PatternInterface) -> Option<Result<IInspectable>> {
        let parts = self.parts.get();
        if parts.option().is_some() {
            let item = of == PatternInterface::SelectionItem;
            return item.then(|| self.to_interface::<ISelectionItemProvider>().cast());
        }
        let said = parts.said();
        let toggles = said.toggle.is_some();
        match of {
            // A check box and a radio button are pressed by their own patterns.
            PatternInterface::Invoke if parts.is_pressable() && !toggles && !parts.is_radio() => {
                Some(self.to_interface::<IInvokeProvider>().cast())
            }
            PatternInterface::Toggle if toggles => {
                Some(self.to_interface::<IToggleProvider>().cast())
            }
            PatternInterface::SelectionItem if said.selected.is_some() => {
                Some(self.to_interface::<ISelectionItemProvider>().cast())
            }
            PatternInterface::Selection if !parts.options().is_empty() => {
                Some(self.to_interface::<ISelectionProvider>().cast())
            }
            PatternInterface::RangeValue if said.range.is_some() => {
                Some(self.to_interface::<IRangeValueProvider>().cast())
            }
            PatternInterface::Value if said.text.is_some() || parts.reads().is_some() => {
                Some(self.to_interface::<IValueProvider>().cast())
            }
            PatternInterface::Text if parts.reads().is_some() => {
                Some(self.to_interface::<ITextProvider>().cast())
            }
            PatternInterface::Scroll if parts.reads().is_some() => {
                Some(self.to_interface::<IScrollProvider>().cast())
            }
            _ => None,
        }
    }

    /// `peer` as assistive technology has it.
    pub(super) fn provider(&self, peer: &AutomationPeer) -> Result<IRawElementProviderSimple> {
        // SAFETY: called from the object's own methods only.
        let own = unsafe { self.base.get::<IAutomationPeerProtected>() }?;
        own.ProviderFromPeer(peer)
    }
}

impl Peer {
    /// Ask for `action` if it is offered, whatever the surface shows: what was
    /// asked for before may be on its way still. Else a surface that is
    /// `already` so has what the client wants.
    fn ask(&self, action: AccessibilityAction, already: bool) -> Result<()> {
        self.if_enabled(|| match self.said().actions.offers(action) {
            true => {
                self.parts.get().act(action);
                Ok(())
            }
            false if already => Ok(()),
            false => Err(INVALID_OPERATION.into()),
        })
    }
}

impl IToggleProvider_Impl for Peer_Impl {
    fn ToggleState(&self) -> Result<ToggleState> {
        Ok(toggle_state(self.said().toggle))
    }

    fn Toggle(&self) -> Result<()> {
        IInvokeProvider_Impl::Invoke(self)
    }
}

impl ISelectionItemProvider_Impl for Peer_Impl {
    fn IsSelected(&self) -> Result<bool> {
        Ok(match self.parts.get().option() {
            Some(option) => option.is_chosen,
            None => self.said().selected == Some(true),
        })
    }

    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        match self.parts.get().option() {
            Some(option) => {
                let group = FrameworkElementAutomationPeer::CreatePeerForElement(&option.group)?;
                self.provider(&group)
            }
            // None to tell of.
            None => Err(windows_core::Error::empty()),
        }
    }

    fn AddToSelection(&self) -> Result<()> {
        self.ask(AccessibilityAction::AddToSelection, self.IsSelected()?)
    }

    fn RemoveFromSelection(&self) -> Result<()> {
        self.ask(
            AccessibilityAction::RemoveFromSelection,
            !self.IsSelected()?,
        )
    }

    /// As a click on it, where the app does not say what can be done with it.
    fn Select(&self) -> Result<()> {
        if !self.said().actions.is_empty() {
            return self.ask(AccessibilityAction::Select, false);
        }
        match self.parts.get().is_pressable() {
            true => IInvokeProvider_Impl::Invoke(self),
            false => Err(INVALID_OPERATION.into()),
        }
    }
}

impl ISelectionProvider_Impl for Peer_Impl {
    fn CanSelectMultiple(&self) -> Result<bool> {
        Ok(false)
    }

    fn IsSelectionRequired(&self) -> Result<bool> {
        Ok(true)
    }

    fn GetSelection(&self) -> Result<windows_core::Array<IRawElementProviderSimple>> {
        let mut chosen = Vec::new();
        if let Some(peer) = self.chosen()? {
            chosen.push(Some(self.provider(&peer)?));
        }
        Ok(windows_core::Array::from_slice(&chosen))
    }
}

impl IRangeValueProvider_Impl for Peer_Impl {
    fn IsReadOnly(&self) -> Result<bool> {
        let can = self.said().range.is_some_and(|range| range.is_writable);
        Ok(!(can && self.is_enabled()))
    }

    fn LargeChange(&self) -> Result<f64> {
        Ok(self.said().range.map_or(0.0, |range| range.large))
    }

    fn Maximum(&self) -> Result<f64> {
        Ok(self.said().range.map_or(0.0, |range| range.max))
    }

    fn Minimum(&self) -> Result<f64> {
        Ok(self.said().range.map_or(0.0, |range| range.min))
    }

    fn SmallChange(&self) -> Result<f64> {
        Ok(self.said().range.map_or(0.0, |range| range.small))
    }

    fn Value(&self) -> Result<f64> {
        Ok(self.said().range.map_or(0.0, |range| range.value))
    }

    fn SetValue(&self, value: f64) -> Result<()> {
        self.set_value(value)
    }
}

/// The value in words; setting it takes the number, as text. Or all of the text that
/// it draws, which is only to read.
impl IValueProvider_Impl for Peer_Impl {
    fn IsReadOnly(&self) -> Result<bool> {
        IRangeValueProvider_Impl::IsReadOnly(self)
    }

    fn Value(&self) -> Result<HSTRING> {
        Ok(match self.parts.get().reads() {
            Some(text) => read(&*text, |text| text.string(0, text.len()))?.into(),
            None => self.said().text.unwrap_or_default().into(),
        })
    }

    fn SetValue(&self, value: &HSTRING) -> Result<()> {
        if self.parts.get().reads().is_some() {
            return Err(INVALID_OPERATION.into());
        }
        match value.to_string_lossy().trim().parse() {
            Ok(value) => self.set_value(value),
            Err(_) => Err(INVALID_ARGUMENT.into()),
        }
    }
}

fn toggle_state(toggle: Option<Toggle>) -> ToggleState {
    match toggle {
        Some(Toggle::On) => ToggleState::On,
        Some(Toggle::Mixed) => ToggleState::Indeterminate,
        _ => ToggleState::Off,
    }
}

/// The peer that assistive technology has asked `element` for, if it has.
pub(crate) fn known_peer(element: &UIElement) -> Option<AutomationPeer> {
    FrameworkElementAutomationPeer::FromElement(element).ok()
}

/// `panel` said `was` and says `now`: tell assistive technology.
pub(crate) fn tell(panel: &UIElement, was: &Said, now: &Said) {
    if was == now {
        return;
    }
    let Some(peer) = known_peer(panel) else {
        return;
    };
    if let (Some(was), Some(now)) = (was.toggle, now.toggle) {
        if was != now {
            // As the enum: XAML tells nobody of a plain number.
            let state = |toggle| IReference::from(toggle_state(Some(toggle)));
            let property = TogglePatternIdentifiers::ToggleStateProperty();
            tell_change(&peer, property, &state(was), &state(now));
        }
    }
    if let (Some(was), Some(now)) = (was.range, now.range) {
        type Range = RangeValuePatternIdentifiers;
        // The limits first: a client may hold the value against them.
        for (property, was, now) in [
            (Range::MinimumProperty(), was.min, now.min),
            (Range::MaximumProperty(), was.max, now.max),
            (Range::SmallChangeProperty(), was.small, now.small),
            (Range::LargeChangeProperty(), was.large, now.large),
            (Range::ValueProperty(), was.value, now.value),
        ] {
            if was != now {
                let (was, now) = (IReference::from(was), IReference::from(now));
                tell_change(&peer, property, &was, &now);
            }
        }
    }
    if was.text != now.text {
        let words = |said: &Said| boxed(said.text.as_deref().unwrap_or_default());
        let property = ValuePatternIdentifiers::ValueProperty();
        tell_change(&peer, property, &words(was), &words(now));
    }
    let selected = |said: &Said| said.selected == Some(true);
    if selected(was) != selected(now) {
        match now.actions.contains(AccessibilityActions::EXTEND) {
            true => tell_one_of_several(&peer, selected(now)),
            false => tell_selected(&peer, selected(now)),
        }
    }
}

/// `property` of `peer` is another now.
fn tell_change(
    peer: &AutomationPeer,
    property: Result<AutomationProperty>,
    was: impl Param<IInspectable>,
    now: impl Param<IInspectable>,
) {
    for_others(property.and_then(|property| peer.RaisePropertyChangedEvent(&property, was, now)));
}

/// It is selected beside others, or no more.
fn tell_one_of_several(peer: &AutomationPeer, on: bool) {
    tell_is_selected(peer, on);
    raise(
        peer,
        match on {
            true => AutomationEvents::SelectionItemPatternOnElementAddedToSelection,
            false => AutomationEvents::SelectionItemPatternOnElementRemovedFromSelection,
        },
    );
}

fn tell_is_selected(peer: &AutomationPeer, on: bool) {
    let property = SelectionItemPatternIdentifiers::IsSelectedProperty();
    tell_change(
        peer,
        property,
        &IReference::from(!on),
        &IReference::from(on),
    );
}

/// It is the chosen one now, or no more.
pub(crate) fn tell_selected(peer: &AutomationPeer, on: bool) {
    tell_is_selected(peer, on);
    if on {
        raise(
            peer,
            AutomationEvents::SelectionItemPatternOnElementSelected,
        );
    }
}

/// Another of `options` is chosen.
pub(crate) fn tell_chosen(options: &[UIElement], was: usize, now: usize) {
    for (at, on) in [(was, false), (now, true)] {
        if let Some(peer) = options.get(at).and_then(known_peer) {
            tell_selected(&peer, on);
        }
    }
}

/// The options of the group are others now.
pub(crate) fn tell_options(group: &UIElement) {
    if let Some(peer) = known_peer(group) {
        raise_children(&peer);
    }
}

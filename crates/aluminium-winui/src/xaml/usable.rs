//! XAML's controls, for assistive technology no more than for the user.
//!
//! A dialog that blocks a window disables it, and Windows keeps the pointer
//! and the keyboard from it. What another program asks for by UI Automation
//! comes past that, and XAML looks at the control alone. But each of its
//! actions first asks the peer it is asked of whether it is enabled. So every
//! control has a peer of ours in the place of its own, derived from it, that
//! says no while the widget is blocked. The control itself stays as it is: it
//! does not turn grey, and keeps the focus for afterwards.
//!
//! The place is `EventsSource`: XAML gives other programs that peer wherever
//! it has the control's own (`GetAPEventsSource`), which is how its lists
//! stand in for the rows. Three things do not go through it:
//!
//! - **Neighbours.** XAML finds them by looking for the very peer it asks
//!   among the children of the peer above, where the control's own is. So ours
//!   lets that one answer, and the window's widgets are in a panel that has a
//!   peer ([`root`]): without one above, XAML looks in another way, which the
//!   control's own peer has no part in.
//! - **The value of a text field**, which our peer has itself ([`Asking`]).
//! - **The rows of a drop-down.** The control's own peer makes theirs. So a
//!   `ComboBox` derives from XAML's and makes a peer of ours itself. All
//!   controls would do as well, but nothing can derive from `ToggleSwitch`.
#![allow(non_snake_case)]

use std::rc::Rc;

use windows_collections::{IIterable, IVector, IVectorView};
use windows_core::{implement_decl, IInspectable, Interface, Ref, Weak, HRESULT, HSTRING};

use super::compose::{composed, Base, WithBase};
use super::local::{on_thread, OneThread};
use super::Result;
use crate::bindings::*;

/// Whether the user can do anything with the widget, as far as what is over
/// its window goes.
pub(crate) type Usable = Rc<dyn Fn() -> bool>;

/// What a control's peers ask, and tell, of its widget.
#[derive(Clone)]
struct Asked {
    usable: Usable,
    /// Another program is about to set the value.
    before: Rc<dyn Fn()>,
}

impl From<Usable> for Asked {
    fn from(usable: Usable) -> Self {
        let before = Rc::new(|| ());
        Self { usable, before }
    }
}

/// A control that assistive technology can work.
pub(crate) trait Class: Interface {
    fn make(usable: Usable) -> Result<Self>;
}

/// One whose own peer ours stands in for.
trait Own: Interface {
    fn new() -> Result<Self>;
    /// A peer like the one it makes for `of`, with `ours` round it.
    fn peer(of: &UIElement, ours: WithBase<OurPeer>) -> Result<AutomationPeer>;
}

macro_rules! own {
    ($($class:ident: $peer:ident,)*) => {$(
        impl Own for $class {
            fn new() -> Result<Self> {
                $class::new()
            }

            fn peer(of: &UIElement, ours: WithBase<OurPeer>) -> Result<AutomationPeer> {
                $peer::CreateInstanceWithOwner_compose(&of.cast::<Self>()?, ours)?.cast()
            }
        }

        impl Class for $class {
            fn make(usable: Usable) -> Result<Self> {
                stood_in(usable.into())
            }
        }
    )*};
}

own! {
    Button: ButtonAutomationPeer,
    CheckBox: CheckBoxAutomationPeer,
    RadioButton: RadioButtonAutomationPeer,
    ScrollViewer: ScrollViewerAutomationPeer,
    Slider: SliderAutomationPeer,
    TextBox: TextBoxAutomationPeer,
    ToggleSwitch: ToggleSwitchAutomationPeer,
}

impl Class for ComboBox {
    fn make(usable: Usable) -> Result<Self> {
        let peer = move |list: &UIElement| {
            let list = list.cast::<ComboBox>()?;
            ours(Weak::new(), usable.clone().into(), |ours| {
                ComboBoxAutomationPeer::CreateInstanceWithOwner_compose(&list, ours)?.cast()
            })
        };
        peered(peer, ComboBox::compose)
    }
}

/// A panel with `inside` in all of it, for the widgets of a window. The user
/// of a screen reader does not come across it.
pub(crate) fn root(inside: &UIElement) -> Result<Grid> {
    let peer = |panel: &UIElement| {
        let panel = panel.cast::<FrameworkElement>()?;
        let usable: Usable = Rc::new(|| true);
        ours(Weak::new(), usable.into(), |ours| {
            FrameworkElementAutomationPeer::CreateInstanceWithOwner_compose(&panel, ours)?.cast()
        })
    };
    let panel = peered(peer, Grid::compose)?;
    AutomationProperties::SetAccessibilityView(&panel, AccessibilityView::Raw)?;
    panel.cast::<IPanel>()?.Children()?.Append(inside)?;
    Ok(panel)
}

/// A text field; `before` is called before another program sets its value, in
/// the same call.
pub(crate) fn text_box(usable: Usable, before: impl Fn() + 'static) -> Result<TextBox> {
    let before = Rc::new(before);
    stood_in(Asked { usable, before })
}

fn stood_in<C: Own>(asked: Asked) -> Result<C> {
    let control = C::new()?;
    let element = control.cast::<UIElement>()?;
    stand_in::<C>(&element, &asked)?;
    // XAML forgets the peer of an element that is hidden and makes another.
    let again = on_thread(move |element: &DependencyObject| {
        let shown = || -> Result<()> {
            let element = element.cast::<UIElement>()?;
            match element.cast::<IUIElement>()?.Visibility()? {
                Visibility::Visible => stand_in::<C>(&element, &asked),
                _ => Ok(()),
            }
        };
        if let Err(error) = shown() {
            panic!("the peer of a control that shows again: {error}");
        }
    });
    let changed = DependencyPropertyChangedCallback::new(move |element, _| {
        if let Ok(element) = element.ok() {
            again.with(element);
        }
    });
    element
        .cast::<IDependencyObject>()?
        .RegisterPropertyChangedCallback(&UIElement::VisibilityProperty()?, &changed)?;
    Ok(control)
}

/// Put a peer of ours in the place of that of `element`, which shows.
fn stand_in<C: Own>(element: &UIElement, asked: &Asked) -> Result<()> {
    let own = FrameworkElementAutomationPeer::CreatePeerForElement(element)?;
    let ours = ours(own.downgrade()?, asked.clone(), |ours| {
        C::peer(element, ours)
    })?;
    own.cast::<IAutomationPeer>()?.SetEventsSource(&ours)
}

/// A peer of ours, derived from the one that `make` makes.
fn ours(
    own: Weak<AutomationPeer>,
    asked: Asked,
    make: impl FnOnce(WithBase<OurPeer>) -> Result<AutomationPeer>,
) -> Result<AutomationPeer> {
    let base = Base::new();
    let peer = OurPeer {
        base: base.clone(),
        own: OneThread::new(own),
        asked: OneThread::new(asked),
    };
    composed(peer, &base, make)
}

/// Makes the peer of an element, as often as XAML asks for one.
type MakePeer = Box<dyn Fn(&UIElement) -> Result<AutomationPeer>>;

implement_decl! {
    #[compose]
    impl Element as Element_Impl: [IUIElementOverrides]
}

struct Element {
    base: Base,
    peer: OneThread<MakePeer>,
}

/// An element of a class of XAML's with the peers that `peer` makes for it:
/// `peered(peer, |element| ComboBox::compose(element))`.
fn peered<R>(
    peer: impl Fn(&UIElement) -> Result<AutomationPeer> + 'static,
    make: impl FnOnce(WithBase<Element>) -> Result<R>,
) -> Result<R> {
    let base = Base::new();
    let element = Element {
        base: base.clone(),
        peer: OneThread::new(Box::new(peer)),
    };
    composed(element, &base, make)
}

impl Element {
    fn overrides(&self) -> Result<IUIElementOverrides> {
        // SAFETY: called from the object's own methods only.
        unsafe { self.base.get() }
    }
}

impl IUIElementOverrides_Impl for Element_Impl {
    fn OnCreateAutomationPeer(&self) -> Result<AutomationPeer> {
        // SAFETY: called from the object's own methods only.
        let element = unsafe { self.base.get::<UIElement>() }?;
        (self.peer.get())(&element)
    }

    fn OnDisconnectVisualChildren(&self) -> Result<()> {
        self.overrides()?.OnDisconnectVisualChildren()
    }

    fn FindSubElementsForTouchTargeting(
        &self,
        point: &Point,
        boundingRect: &Rect,
    ) -> Result<IIterable<IIterable<Point>>> {
        self.overrides()?
            .FindSubElementsForTouchTargeting(*point, *boundingRect)
    }

    fn GetChildrenInTabFocusOrder(&self) -> Result<IIterable<DependencyObject>> {
        self.overrides()?.GetChildrenInTabFocusOrder()
    }

    fn OnKeyboardAcceleratorInvoked(
        &self,
        args: Ref<KeyboardAcceleratorInvokedEventArgs>,
    ) -> Result<()> {
        self.overrides()?.OnKeyboardAcceleratorInvoked(args.ok()?)
    }

    fn OnProcessKeyboardAccelerators(
        &self,
        args: Ref<ProcessKeyboardAcceleratorEventArgs>,
    ) -> Result<()> {
        self.overrides()?.OnProcessKeyboardAccelerators(args.ok()?)
    }

    fn OnBringIntoViewRequested(&self, e: Ref<BringIntoViewRequestedEventArgs>) -> Result<()> {
        self.overrides()?.OnBringIntoViewRequested(e.ok()?)
    }

    fn PopulatePropertyInfoOverride(
        &self,
        propertyName: &HSTRING,
        animationPropertyInfo: Ref<AnimationPropertyInfo>,
    ) -> Result<()> {
        self.overrides()?.PopulatePropertyInfoOverride(
            &propertyName.to_string_lossy(),
            animationPropertyInfo.ok()?,
        )
    }
}

implement_decl! {
    #[compose]
    impl OurPeer as OurPeer_Impl: [IAutomationPeerOverrides, IItemsControlAutomationPeerOverrides]
}

struct OurPeer {
    base: Base,
    /// The one that it stands in for, if any, which holds it.
    own: OneThread<Weak<AutomationPeer>>,
    asked: OneThread<Asked>,
}

impl OurPeer {
    fn base(&self) -> Result<IAutomationPeerOverrides> {
        // SAFETY: called from the object's own methods only.
        unsafe { self.base.get() }
    }
}

/// For the peer of a list: XAML asks no other.
impl IItemsControlAutomationPeerOverrides_Impl for OurPeer_Impl {
    fn OnCreateItemAutomationPeer(&self, item: Ref<IInspectable>) -> Result<ItemAutomationPeer> {
        // SAFETY: called from the object's own methods only.
        let list = unsafe { self.base.get::<ComboBoxAutomationPeer>() }?;
        let row = ours(Weak::new(), self.asked.get().clone(), |ours| {
            ComboBoxItemDataAutomationPeer::CreateInstanceWithParentAndItem_compose(
                item.ok()?,
                &list,
                ours,
            )?
            .cast()
        })?;
        row.cast()
    }
}

implement_decl! {
    impl Asking as Asking_Impl: [IValueProvider]
}

/// The value of a text field for assistive technology, refused while the field
/// cannot be used, as the other actions are.
struct Asking {
    /// Another program may keep this for longer than the field lives.
    field: OneThread<Weak<ITextBox>>,
    asked: OneThread<Asked>,
}

impl Asking {
    fn field(&self) -> Result<ITextBox> {
        /// `UIA_E_ELEMENTNOTAVAILABLE`.
        const GONE: HRESULT = HRESULT(0x8004_0201_u32 as i32);
        Ok(self.field.get().upgrade().ok_or(GONE)?)
    }
}

impl IValueProvider_Impl for Asking_Impl {
    fn IsReadOnly(&self) -> Result<bool> {
        Ok(false)
    }

    fn Value(&self) -> Result<HSTRING> {
        self.field()?.Text().map(Into::into)
    }

    fn SetValue(&self, value: &HSTRING) -> Result<()> {
        /// `UIA_E_ELEMENTNOTENABLED`, as from XAML's other actions.
        const NOT_ENABLED: HRESULT = HRESULT(0x8004_0200_u32 as i32);
        let field = self.field()?;
        let asked = self.asked.get();
        if !(asked.usable)() || !field.cast::<IControl>()?.IsEnabled()? {
            return Err(NOT_ENABLED.into());
        }
        (asked.before)();
        field.SetText(&value.to_string_lossy())
    }
}

impl IAutomationPeerOverrides_Impl for OurPeer_Impl {
    fn GetPatternCore(&self, patternInterface: PatternInterface) -> Result<IInspectable> {
        // SAFETY: called from the object's own methods only.
        let field = match patternInterface {
            PatternInterface::Value => unsafe { self.base.get::<TextBoxAutomationPeer>() }.ok(),
            _ => None,
        };
        let Some(field) = field else {
            return self.base()?.GetPatternCore(patternInterface);
        };
        let owner = field.cast::<IFrameworkElementAutomationPeer>()?.Owner()?;
        let asking = IValueProvider::from(Asking {
            field: OneThread::new(owner.cast::<ITextBox>()?.downgrade()?),
            asked: OneThread::new(self.asked.get().clone()),
        });
        asking.cast()
    }

    fn GetAutomationControlTypeCore(&self) -> Result<AutomationControlType> {
        self.base()?.GetAutomationControlTypeCore()
    }

    fn GetLocalizedControlTypeCore(&self) -> Result<HSTRING> {
        self.base()?.GetLocalizedControlTypeCore().map(Into::into)
    }

    fn GetClassNameCore(&self) -> Result<HSTRING> {
        self.base()?.GetClassNameCore().map(Into::into)
    }

    fn GetNameCore(&self) -> Result<HSTRING> {
        self.base()?.GetNameCore().map(Into::into)
    }

    fn GetChildrenCore(&self) -> Result<IVector<AutomationPeer>> {
        self.base()?.GetChildrenCore()
    }

    fn IsContentElementCore(&self) -> Result<bool> {
        self.base()?.IsContentElementCore()
    }

    fn IsControlElementCore(&self) -> Result<bool> {
        self.base()?.IsControlElementCore()
    }

    fn GetLiveSettingCore(&self) -> Result<AutomationLiveSetting> {
        self.base()?.GetLiveSettingCore()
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

    /// Its parent has the control's own peer among its children, and XAML
    /// looks for the very one it asks.
    fn NavigateCore(&self, direction: AutomationNavigationDirection) -> Result<IInspectable> {
        let own = self.own.get().upgrade();
        match (direction, own) {
            (
                AutomationNavigationDirection::NextSibling
                | AutomationNavigationDirection::PreviousSibling,
                Some(own),
            ) => own.cast::<IAutomationPeer>()?.Navigate(direction),
            _ => self.base()?.NavigateCore(direction),
        }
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
        self.base()?.HasKeyboardFocusCore()
    }

    /// XAML's actions ask this before they do anything.
    fn IsEnabledCore(&self) -> Result<bool> {
        Ok((self.asked.get().usable)() && self.base()?.IsEnabledCore()?)
    }

    fn IsKeyboardFocusableCore(&self) -> Result<bool> {
        self.base()?.IsKeyboardFocusableCore()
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
        self.base()?.SetFocusCore()
    }

    fn GetPeerFromPointCore(&self, point: &Point) -> Result<AutomationPeer> {
        self.base()?.GetPeerFromPointCore(*point)
    }

    fn GetElementFromPointCore(&self, pointInWindowCoordinates: &Point) -> Result<IInspectable> {
        self.base()?
            .GetElementFromPointCore(*pointInWindowCoordinates)
    }

    fn GetFocusedElementCore(&self) -> Result<IInspectable> {
        self.base()?.GetFocusedElementCore()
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
        self.base()?.GetPositionInSetCore()
    }

    fn GetSizeOfSetCore(&self) -> Result<i32> {
        self.base()?.GetSizeOfSetCore()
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

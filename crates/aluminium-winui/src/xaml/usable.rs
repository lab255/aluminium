//! XAML's controls, for assistive technology no more than for the user.
//!
//! A dialog that blocks a window disables it, and Windows keeps the pointer
//! and the keyboard from it. What another program asks for by UI Automation
//! comes past that, and XAML looks at the control alone. But each of its
//! actions first asks the peer it is asked of whether it is enabled. So every
//! control has a peer of ours in the place of its own, derived from it, that
//! says no while the widget is blocked, hidden or gone: another program may have
//! got the action before. The control itself stays as it is: it does not turn
//! grey, and keeps the focus for afterwards.
//!
//! The place is `EventsSource`: XAML gives other programs that peer wherever
//! it has the control's own (`GetAPEventsSource`), which is how its lists
//! stand in for the rows. Three things do not go through it:
//!
//! - **What is in a peer.** XAML looks for the very peer it asks among the children
//!   of the one above: for its neighbours, and for what is at a place, which is the
//!   one above if it is not there. So all peers of ours name ours ([`stood_for`]),
//!   and the window's widgets are in a panel that has one ([`root`]). Above a part of
//!   a control is the control's own peer, so a part is looked for there too.
//! - **The value of a text field** or a password field, which our peer has itself
//!   ([`Asking`]), and that of a number, which it asks the control's peer for
//!   once it may ([`Passing`]). A number box has parts with peers of their own
//!   ([`stand_in_parts`]).
//! - **The rows of a drop-down.** The control's own peer makes theirs. So a
//!   `ComboBox` derives from XAML's and makes a peer of ours itself. All
//!   controls would do as well, but nothing can derive from `ToggleSwitch`.
//!
//! An element tells its own peer alone that it is gone. Ours may be there a little
//! longer, and XAML would ask it where it was. So what is in a control has the
//! control's own peer as its parent ([`settle_parents`]), and for other programs that
//! is ours.
//!
//! **A calendar and its days** have peers that no class of ours can derive from.
//! Ours ask those for what they are and what is in them
//! ([`OurPeer::through`]), and answer for the value and the choice themselves.
#![allow(non_snake_case)]

use std::cell::RefCell;
use std::rc::{self, Rc};
use std::sync::atomic::{AtomicUsize, Ordering};

use windows_collections::{IIterable, IVector, IVectorView};
use windows_core::{implement_decl, IInspectable, Interface, Ref, Weak, HRESULT, HSTRING};

use super::compose::{composed, Base, WithBase};
use super::local::{later, on_thread, OneThread};
use super::panel::{known_peer, tell_selected, INVALID_OPERATION};
use super::Result;
use crate::bindings::*;

/// Whether the user can do anything with the widget, as far as that it is there
/// and what is over its window go.
pub(crate) type Usable = Rc<dyn Fn() -> bool>;

/// Whether the widget is the chosen one of several, if the app said so or not.
pub(crate) type Selected = Rc<dyn Fn() -> Option<bool>>;

/// What the peers of a whole widget ask of it.
pub(crate) struct Says {
    pub usable: Usable,
    pub selected: Selected,
}

/// What a control's peers ask, and tell, of its widget.
#[derive(Clone)]
struct Asked {
    usable: Usable,
    selected: Selected,
    /// Another program is about to set the value.
    before: Rc<dyn Fn()>,
    /// It has set it, or could not. Of a number: what it has set.
    after: Rc<dyn Fn(Option<f64>)>,
    /// What another program is told of a number's steps.
    step: Rc<dyn Fn() -> f64>,
    /// The control, for a part of one, or a row of a list.
    part_of: Option<Weak<UIElement>>,
    /// Of a calendar, and with `part_of` of a day in it.
    month: Option<rc::Weak<dyn Month>>,
    /// The control's own peer says what is in it.
    own_inside: bool,
}

/// What the peers of a calendar and its days ask of it. A day is its element.
pub(crate) trait Month {
    /// The value in words.
    fn words(&self) -> String;
    /// Whether the limits have `day`.
    fn allows(&self, day: &UIElement) -> bool;
    /// The user chooses `day`, which may be chosen already.
    fn choose(&self, day: &UIElement) -> Result<()>;
}

impl From<Usable> for Asked {
    fn from(usable: Usable) -> Self {
        Self {
            usable,
            selected: Rc::new(|| None),
            before: Rc::new(|| ()),
            after: Rc::new(|_| ()),
            step: Rc::new(|| 0.0),
            part_of: None,
            month: None,
            own_inside: false,
        }
    }
}

impl From<Says> for Asked {
    fn from(says: Says) -> Self {
        Self {
            selected: says.selected,
            ..says.usable.into()
        }
    }
}

/// A control that assistive technology can work.
pub(crate) trait Class: Interface {
    fn make(says: Says) -> Result<Self>;
}

/// One whose own peer ours stands in for.
trait Own: Interface {
    fn new() -> Result<Self>;
    /// A peer like the one it makes for `of`, with `ours` round it.
    fn peer(of: &UIElement, ours: WithBase<OurPeer>) -> Result<AutomationPeer>;
}

macro_rules! own {
    ($($class:ident: $peer:ident $make:ident,)*) => {$(
        impl Own for $class {
            fn new() -> Result<Self> {
                $class::new()
            }

            fn peer(of: &UIElement, ours: WithBase<OurPeer>) -> Result<AutomationPeer> {
                $peer::$make(&of.cast::<Self>()?, ours)?.cast()
            }
        }

        impl Class for $class {
            fn make(says: Says) -> Result<Self> {
                stood_in(says.into())
            }
        }
    )*};
}

own! {
    Button: ButtonAutomationPeer CreateInstanceWithOwner_compose,
    CheckBox: CheckBoxAutomationPeer CreateInstanceWithOwner_compose,
    NumberBox: NumberBoxAutomationPeer CreateInstance_compose,
    PasswordBox: PasswordBoxAutomationPeer CreateInstanceWithOwner_compose,
    ProgressBar: ProgressBarAutomationPeer CreateInstance_compose,
    RadioButton: RadioButtonAutomationPeer CreateInstanceWithOwner_compose,
    RepeatButton: RepeatButtonAutomationPeer CreateInstanceWithOwner_compose,
    ScrollViewer: ScrollViewerAutomationPeer CreateInstanceWithOwner_compose,
    Slider: SliderAutomationPeer CreateInstanceWithOwner_compose,
    TextBox: TextBoxAutomationPeer CreateInstanceWithOwner_compose,
    ToggleSwitch: ToggleSwitchAutomationPeer CreateInstanceWithOwner_compose,
}

impl Class for ComboBox {
    fn make(says: Says) -> Result<Self> {
        let asked = Asked::from(says);
        let peer = move |list: &UIElement| {
            let list = list.cast::<ComboBox>()?;
            ours(Weak::new(), asked.clone(), |ours| {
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
        let usable: Usable = Rc::new(|| true);
        ours(Weak::new(), usable.into(), |ours| plain_peer(panel, ours))
    };
    let panel = peered(peer, Grid::compose)?;
    AutomationProperties::SetAccessibilityView(&panel, AccessibilityView::Raw)?;
    panel.cast::<IPanel>()?.Children()?.Append(inside)?;
    Ok(panel)
}

/// A text field; `before` is called before another program sets its value, in
/// the same call.
pub(crate) fn text_box(says: Says, before: impl Fn() + 'static) -> Result<TextBox> {
    stood_in(Asked {
        before: Rc::new(before),
        ..says.into()
    })
}

/// The same for a password, and `after` is called after it.
pub(crate) fn password_box(
    says: Says,
    before: impl Fn() + 'static,
    after: impl Fn() + 'static,
) -> Result<PasswordBox> {
    stood_in(Asked {
        before: Rc::new(before),
        after: Rc::new(move |_| after()),
        ..says.into()
    })
}

/// The same for a number box, and `after` is called after it, with the number if
/// it could be set: the control says nothing of one that it has already. `step`
/// is what is told of its steps, for the control knows of none. Its parts are
/// for [`stand_in_parts`].
pub(crate) fn number_box(
    says: Says,
    before: impl Fn() + 'static,
    after: impl Fn(Option<f64>) + 'static,
    step: impl Fn() -> f64 + 'static,
) -> Result<NumberBox> {
    stood_in(Asked {
        before: Rc::new(before),
        after: Rc::new(after),
        step: Rc::new(step),
        ..says.into()
    })
}

fn stood_in<C: Own>(asked: Asked) -> Result<C> {
    let control = C::new()?;
    let element = control.cast::<UIElement>()?;
    each_time(&element, move |element| stand_in::<C>(element, &asked))?;
    Ok(control)
}

/// The same for the parts of `control`'s template that other programs can
/// work: they come with it, and have the peers XAML makes. `before` and `after`
/// are called when one sets the text, in the same call.
pub(crate) fn stand_in_parts(
    control: &UIElement,
    fields: Vec<TextBox>,
    buttons: Vec<RepeatButton>,
    usable: Usable,
    before: impl Fn() + 'static,
    after: impl Fn() + 'static,
) -> Result<()> {
    let asked = Asked {
        before: Rc::new(before),
        after: Rc::new(move |_| after()),
        part_of: Some(control.downgrade()?),
        ..usable.into()
    };
    each_time(control, move |_| {
        for field in &fields {
            stand_in::<TextBox>(&field.cast()?, &asked)?;
        }
        for button in &buttons {
            stand_in::<RepeatButton>(&button.cast()?, &asked)?;
        }
        Ok(())
    })
}

/// The same for the buttons in the template of `control`, a text field's for
/// clearing it say: they work behind a dialog else.
pub(crate) fn stand_in_buttons(control: &UIElement, usable: Usable) -> Result<()> {
    stand_in_all::<Button>(control, usable.into())
}

/// The same for what scrolls in the template of `view`, a calendar. The days are
/// found at their places only if the peer above them names ours. Which of them
/// show, the control's own peer knows.
pub(crate) fn stand_in_scrolls(view: &UIElement, usable: Usable) -> Result<()> {
    let asked = Asked {
        own_inside: true,
        ..usable.into()
    };
    stand_in_all::<ScrollViewer>(view, asked)
}

fn stand_in_all<C: Own>(control: &UIElement, asked: Asked) -> Result<()> {
    let mut parts = Vec::new();
    parts_in::<C>(&control.cast()?, &mut parts)?;
    let asked = Asked {
        part_of: Some(control.downgrade()?),
        ..asked
    };
    for part in &parts {
        let asked = asked.clone();
        // They come and go by themselves too.
        each_time(part, move |part| stand_in_shown::<C>(part, &asked))?;
    }
    each_time(control, move |_| {
        (parts.iter()).try_for_each(|part| stand_in_shown::<C>(part, &asked))
    })
}

/// Put a peer of ours in the place of that of `view`, a calendar.
pub(crate) fn stand_in_calendar(
    view: &UIElement,
    usable: Usable,
    month: rc::Weak<dyn Month>,
) -> Result<()> {
    let asked = Asked {
        month: Some(month),
        ..usable.into()
    };
    each_time(view, move |view| stand_in_by(view, &asked, plain_peer))
}

/// The same for one of its days, which may come to show another.
pub(crate) fn stand_in_day(
    day: &UIElement,
    view: &UIElement,
    usable: Usable,
    month: rc::Weak<dyn Month>,
) -> Result<()> {
    let asked = Asked {
        part_of: Some(view.downgrade()?),
        month: Some(month),
        ..usable.into()
    };
    each_time(day, move |day| stand_in_by(day, &asked, plain_peer))
}

/// A peer that knows of an element's place, its state and its name.
fn plain_peer(of: &UIElement, ours: WithBase<OurPeer>) -> Result<AutomationPeer> {
    let of = of.cast::<FrameworkElement>()?;
    FrameworkElementAutomationPeer::CreateInstanceWithOwner_compose(&of, ours)?.cast()
}

/// No room for the button that clears `control`, a text field: what is around it has
/// one, or wants none. The template shows it and hides it, and never asks for its
/// width.
pub(crate) fn leave_out_clear_button(control: &UIElement) -> Result<()> {
    let mut buttons = Vec::new();
    parts_in::<Button>(&control.cast()?, &mut buttons)?;
    for button in &buttons {
        let button = button.cast::<IFrameworkElement>()?;
        if button.Name()? == "DeleteButton" {
            button.SetMinWidth(0.0)?;
            button.SetMaxWidth(0.0)?;
        }
    }
    Ok(())
}

/// What does not show has no peer.
fn stand_in_shown<C: Own>(part: &UIElement, asked: &Asked) -> Result<()> {
    match part.cast::<IUIElement>()?.Visibility()? {
        Visibility::Visible => stand_in::<C>(part, asked),
        _ => Ok(()),
    }
}

/// The outermost parts of a class in `element`.
fn parts_in<C: Interface>(element: &DependencyObject, parts: &mut Vec<UIElement>) -> Result<()> {
    for i in 0..VisualTreeHelper::GetChildrenCount(element)? {
        let child = VisualTreeHelper::GetChild(element, i)?;
        match child.cast::<C>() {
            Ok(part) => parts.push(part.cast()?),
            Err(_) => parts_in::<C>(&child, parts)?,
        }
    }
    Ok(())
}

/// Do `put` for `element` now and each time it shows again: XAML forgets the
/// peers of what is hidden and makes others.
fn each_time(element: &UIElement, put: impl Fn(&UIElement) -> Result<()> + 'static) -> Result<()> {
    put(element)?;
    let again = on_thread(move |element: &DependencyObject| {
        let shown = || -> Result<()> {
            let element = element.cast::<UIElement>()?;
            match element.cast::<IUIElement>()?.Visibility()? {
                Visibility::Visible => put(&element),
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
    Ok(())
}

/// Put a peer of ours in the place of that of `element`, which shows.
fn stand_in<C: Own>(element: &UIElement, asked: &Asked) -> Result<()> {
    stand_in_by(element, asked, C::peer)
}

/// The same with the peer that `make` makes for it, with ours round it.
fn stand_in_by(
    element: &UIElement,
    asked: &Asked,
    make: fn(&UIElement, WithBase<OurPeer>) -> Result<AutomationPeer>,
) -> Result<()> {
    let own = FrameworkElementAutomationPeer::CreatePeerForElement(element)?;
    let ours = ours(own.downgrade()?, asked.clone(), |ours| make(element, ours))?;
    own.cast::<IAutomationPeer>()?.SetEventsSource(&ours)
}

/// `children` of a peer of ours, with ours in the place of those they stand in
/// for.
pub(super) fn stood_for(children: IVector<AutomationPeer>) -> Result<IVector<AutomationPeer>> {
    Ok(both_of(children)?.0)
}

/// The same, and those that none stands in for.
fn both_of(
    children: IVector<AutomationPeer>,
) -> Result<(IVector<AutomationPeer>, Vec<AutomationPeer>)> {
    let (mut peers, mut alone) = (Vec::new(), Vec::new());
    for n in 0..children.Size()? {
        let own = children.GetAt(n)?;
        let ours = own.cast::<IAutomationPeer>()?.EventsSource();
        if ours.is_err() {
            alone.push(own.clone());
        }
        peers.push(Some(ours.unwrap_or(own)));
    }
    Ok((peers.into(), alone))
}

/// What a peer of ours has said is in it, with the peer that it stands in for.
type Said = (AutomationPeer, Vec<AutomationPeer>);

thread_local! {
    static SAID: RefCell<Vec<Said>> = const { RefCell::new(Vec::new()) };
}

/// XAML makes a peer of ours the parent of all that it says is in it. Those that none
/// stands in for get the control's own one instead: now, if anything may go next.
///
/// One that XAML refuses keeps the parent it has, and the app goes on. Tests fail by
/// [`refused_parents`].
pub(crate) fn settle_parents() {
    for (own, inside) in SAID.take() {
        for peer in inside {
            let peer = peer.cast::<IAutomationPeer>();
            if let Err(why) = peer.and_then(|peer| peer.SetParent(&own)) {
                if REFUSED.fetch_add(1, Ordering::SeqCst) == 0 {
                    eprintln!("aluminium-winui: the parent of a peer is not set: {why}");
                }
            }
        }
    }
}

/// How many parents [`settle_parents`] could not set.
static REFUSED: AtomicUsize = AtomicUsize::new(0);

#[doc(hidden)]
pub fn refused_parents() -> usize {
    REFUSED.load(Ordering::SeqCst)
}

/// A peer of ours, derived from the one that `make` makes.
fn ours(
    own: Weak<AutomationPeer>,
    asked: Asked,
    make: impl FnOnce(WithBase<OurPeer>) -> Result<AutomationPeer>,
) -> Result<AutomationPeer> {
    let base = Base::new();
    let peer = OurPeer {
        _one: One::new(),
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

/// How many peers of ours there are: for what measures that they end.
static PEERS: AtomicUsize = AtomicUsize::new(0);

#[doc(hidden)]
pub fn peers() -> usize {
    PEERS.load(Ordering::SeqCst)
}

/// Counted as long as it is there.
struct One;

impl One {
    fn new() -> Self {
        PEERS.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for One {
    fn drop(&mut self) {
        PEERS.fetch_sub(1, Ordering::SeqCst);
    }
}

struct OurPeer {
    _one: One,
    base: Base,
    /// The one that it stands in for, if any, which holds it.
    own: OneThread<Weak<AutomationPeer>>,
    asked: OneThread<Asked>,
}

impl OurPeer {
    fn owner(&self) -> Result<UIElement> {
        // SAFETY: called from the object's own methods only.
        unsafe { self.base.get::<IFrameworkElementAutomationPeer>() }?.Owner()
    }

    /// Whether it is of a part whose control has left the window. The part
    /// itself does not say so.
    fn has_left(&self) -> bool {
        let Some(control) = &self.asked.get().part_of else {
            return false;
        };
        let there = (control.upgrade())
            .and_then(|control| control.cast::<IFrameworkElement>().ok()?.IsLoaded().ok());
        there != Some(true)
    }

    /// Whether another program may do anything with it: XAML's actions ask that.
    fn is_usable(&self) -> Result<bool> {
        let asked = self.asked.get();
        // The rows of a list do not say that the list is disabled.
        let around = match &asked.part_of {
            Some(control) => match control.upgrade() {
                Some(control) => control.cast::<IControl>()?.IsEnabled()?,
                None => false,
            },
            None => true,
        };
        Ok((asked.usable)() && around)
    }

    fn asking(&self) -> Result<IInspectable> {
        let asking = IValueProvider::from(Asking {
            field: OneThread::new(self.owner()?.downgrade()?),
            asked: OneThread::new(self.asked.get().clone()),
        });
        asking.cast()
    }

    fn passing(&self, own: IInspectable) -> Result<IInspectable> {
        let passing = IRangeValueProvider::from(Passing {
            control: OneThread::new(self.owner()?.downgrade()?),
            asked: OneThread::new(self.asked.get().clone()),
            own: OneThread::new(own.downgrade()?),
        });
        passing.cast()
    }

    /// XAML's own peer, which knows what a calendar or a day is, and what is in
    /// one. `None`: ours is derived from a peer of that kind.
    fn through(&self) -> Result<Option<IAutomationPeer>> {
        let asked = self.asked.get();
        if asked.month.is_none() && !asked.own_inside {
            return Ok(None);
        }
        let own = self.own.get().upgrade().ok_or(GONE)?;
        own.cast().map(Some)
    }

    /// `of` of a calendar or one of its days.
    fn pattern_through(&self, own: &IAutomationPeer, of: PatternInterface) -> Result<IInspectable> {
        let asked = self.asked.get().clone();
        match (of, asked.part_of.is_some()) {
            (PatternInterface::Value, false) => {
                IValueProvider::from(Words(OneThread::new(asked))).cast()
            }
            (PatternInterface::SelectionItem, true) => {
                let choosing = ISelectionItemProvider::from(Choosing {
                    day: OneThread::new(self.owner()?.downgrade()?),
                    own: OneThread::new(own.GetPattern(of)?.downgrade()?),
                    asked: OneThread::new(asked),
                });
                choosing.cast()
            }
            _ => own.GetPattern(of),
        }
    }

    fn base(&self) -> Result<IAutomationPeerOverrides> {
        // SAFETY: called from the object's own methods only.
        unsafe { self.base.get() }
    }

    /// Whether its widget is the chosen one of several.
    fn chosen(&self) -> Result<IInspectable> {
        let chosen = ISelectionItemProvider::from(Chosen {
            control: OneThread::new(self.owner()?.downgrade()?),
            asked: OneThread::new(self.asked.get().clone()),
        });
        chosen.cast()
    }
}

/// For the peer of a list: XAML asks no other.
impl IItemsControlAutomationPeerOverrides_Impl for OurPeer_Impl {
    fn OnCreateItemAutomationPeer(&self, item: Ref<IInspectable>) -> Result<ItemAutomationPeer> {
        // SAFETY: called from the object's own methods only.
        let list = unsafe { self.base.get::<ComboBoxAutomationPeer>() }?;
        let asked = Asked {
            part_of: Some(self.owner()?.downgrade()?),
            ..self.asked.get().clone()
        };
        let row = ours(Weak::new(), asked, |ours| {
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

/// The value of a text field or a password field for assistive technology,
/// refused while the field cannot be used, as the other actions are.
struct Asking {
    /// Another program may keep this for longer than the field lives.
    field: OneThread<Weak<UIElement>>,
    asked: OneThread<Asked>,
}

impl Asking {
    fn field(&self) -> Result<UIElement> {
        Ok(self.field.get().upgrade().ok_or(GONE)?)
    }
}

implement_decl! {
    impl Passing as Passing_Impl: [IRangeValueProvider]
}

/// The value of a number box: asks whether the control may be used, and then
/// its own peer.
struct Passing {
    /// Another program may keep this for longer than the control lives.
    control: OneThread<Weak<UIElement>>,
    asked: OneThread<Asked>,
    /// The pattern of the control's own kind of peer.
    own: OneThread<Weak<IInspectable>>,
}

impl Passing {
    /// The pattern, while there is a control.
    fn own<P: Interface>(&self) -> Result<P> {
        self.control.get().upgrade().ok_or(GONE)?;
        self.own.get().upgrade().ok_or(GONE)?.cast()
    }

    /// The same for a change, which the user must be able to do too, and which
    /// is about to be made.
    fn allowed<P: Interface>(&self) -> Result<P> {
        let control = self.control.get().upgrade().ok_or(GONE)?;
        let asked = self.asked.get();
        allowed(&control, &asked.usable)?;
        (asked.before)();
        self.own()
    }
}

implement_decl! {
    impl Words as Words_Impl: [IValueProvider]
}

/// The value of a calendar, to be read.
struct Words(OneThread<Asked>);

impl IValueProvider_Impl for Words_Impl {
    fn IsReadOnly(&self) -> Result<bool> {
        Ok(true)
    }

    fn Value(&self) -> Result<HSTRING> {
        let month = self.0.get().month.as_ref().and_then(rc::Weak::upgrade);
        Ok(month.ok_or(GONE)?.words().into())
    }

    fn SetValue(&self, _value: &HSTRING) -> Result<()> {
        Err(INVALID_OPERATION.into())
    }
}

implement_decl! {
    impl Choosing as Choosing_Impl: [ISelectionItemProvider]
}

/// The choice of a day.
struct Choosing {
    /// Another program may keep this for longer than the day is there.
    day: OneThread<Weak<UIElement>>,
    /// The pattern of the day's own peer.
    own: OneThread<Weak<IInspectable>>,
    asked: OneThread<Asked>,
}

impl Choosing {
    fn own(&self) -> Result<ISelectionItemProvider> {
        self.own.get().upgrade().ok_or(GONE)?.cast()
    }

    fn choose(&self) -> Result<()> {
        let asked = self.asked.get();
        let view = asked.part_of.as_ref().and_then(Weak::upgrade);
        let month = asked.month.as_ref().and_then(rc::Weak::upgrade);
        let day = self.day.get().upgrade().ok_or(GONE)?;
        let month = month.ok_or(GONE)?;
        allowed(&view.ok_or(GONE)?, &asked.usable)?;
        match month.allows(&day) {
            true => month.choose(&day),
            false => Err(NOT_ENABLED.into()),
        }
    }
}

impl ISelectionItemProvider_Impl for Choosing_Impl {
    fn IsSelected(&self) -> Result<bool> {
        self.own()?.IsSelected()
    }

    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        self.own()?.SelectionContainer()
    }

    fn AddToSelection(&self) -> Result<()> {
        self.choose()
    }

    /// One day is always chosen.
    fn RemoveFromSelection(&self) -> Result<()> {
        Err(INVALID_OPERATION.into())
    }

    fn Select(&self) -> Result<()> {
        self.choose()
    }
}

implement_decl! {
    impl Chosen as Chosen_Impl: [ISelectionItemProvider]
}

/// Of a control that stands for one of several, a row or a tab. To select it is
/// to press it, as with a drawn one (`xaml/panel/patterns.rs`).
struct Chosen {
    /// Another program may keep this for longer than the control lives.
    control: OneThread<Weak<UIElement>>,
    asked: OneThread<Asked>,
}

impl ISelectionItemProvider_Impl for Chosen_Impl {
    fn IsSelected(&self) -> Result<bool> {
        self.control.get().upgrade().ok_or(GONE)?;
        Ok((self.asked.get().selected)() == Some(true))
    }

    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        // None to tell of.
        Err(windows_core::Error::empty())
    }

    /// One at a time is selected, so this is no way to add another.
    fn AddToSelection(&self) -> Result<()> {
        match self.IsSelected()? {
            true => Ok(()),
            false => Err(INVALID_OPERATION.into()),
        }
    }

    fn RemoveFromSelection(&self) -> Result<()> {
        match self.IsSelected()? {
            true => Err(INVALID_OPERATION.into()),
            false => Ok(()),
        }
    }

    fn Select(&self) -> Result<()> {
        let control = self.control.get().upgrade().ok_or(GONE)?;
        allowed(&control, &self.asked.get().usable)?;
        let own = FrameworkElementAutomationPeer::CreatePeerForElement(&control)?;
        let press = own
            .cast::<IAutomationPeerOverrides>()?
            .GetPatternCore(PatternInterface::Invoke)
            .and_then(|press| press.cast::<IInvokeProvider>());
        press.map_err(|_| INVALID_OPERATION)?.Invoke()
    }
}

/// The widget of `control` is the chosen one now, or no more: tell assistive
/// technology, if it has asked for the control.
pub(crate) fn tell_chosen(control: &UIElement, on: bool) -> Result<()> {
    let Some(own) = known_peer(control) else {
        return Ok(());
    };
    let ours = own.cast::<IAutomationPeer>()?.EventsSource().unwrap_or(own);
    let item = ours
        .cast::<IAutomationPeerOverrides>()?
        .GetPatternCore(PatternInterface::SelectionItem);
    match item {
        Ok(_) => tell_selected(&ours, on),
        // It is none: a control without a peer of ours.
        Err(_) => Ok(()),
    }
}

/// Windows' own, for this release of `windows-core`.
const E_ACCESSDENIED: HRESULT = HRESULT(0x8007_0005_u32 as i32);

/// `UIA_E_ELEMENTNOTAVAILABLE`.
const GONE: HRESULT = HRESULT(0x8004_0201_u32 as i32);

/// `UIA_E_ELEMENTNOTENABLED`, as from XAML's own actions.
const NOT_ENABLED: HRESULT = HRESULT(0x8004_0200_u32 as i32);

impl IRangeValueProvider_Impl for Passing_Impl {
    fn IsReadOnly(&self) -> Result<bool> {
        self.own::<IRangeValueProvider>()?.IsReadOnly()
    }

    fn LargeChange(&self) -> Result<f64> {
        self.own::<IRangeValueProvider>()?;
        Ok((self.asked.get().step)() * 10.0)
    }

    fn Maximum(&self) -> Result<f64> {
        self.own::<IRangeValueProvider>()?.Maximum()
    }

    fn Minimum(&self) -> Result<f64> {
        self.own::<IRangeValueProvider>()?.Minimum()
    }

    fn SmallChange(&self) -> Result<f64> {
        self.own::<IRangeValueProvider>()?;
        Ok((self.asked.get().step)())
    }

    fn Value(&self) -> Result<f64> {
        self.own::<IRangeValueProvider>()?.Value()
    }

    fn SetValue(&self, value: f64) -> Result<()> {
        let own = self.allowed::<IRangeValueProvider>()?;
        let done = own.SetValue(value);
        (self.asked.get().after)(done.is_ok().then_some(value));
        done
    }
}

/// An error unless the user could do it too.
fn allowed(control: &UIElement, usable: &Usable) -> Result<()> {
    match usable() && control.cast::<IControl>()?.IsEnabled()? {
        true => Ok(()),
        false => Err(NOT_ENABLED.into()),
    }
}

impl IValueProvider_Impl for Asking_Impl {
    fn IsReadOnly(&self) -> Result<bool> {
        Ok(false)
    }

    fn Value(&self) -> Result<HSTRING> {
        match self.field()?.cast::<ITextBox>() {
            Ok(field) => field.Text().map(Into::into),
            // Nobody reads a password.
            Err(_) => Err(E_ACCESSDENIED.into()),
        }
    }

    fn SetValue(&self, value: &HSTRING) -> Result<()> {
        let field = self.field()?;
        let asked = self.asked.get();
        allowed(&field, &asked.usable)?;
        (asked.before)();
        let value = value.to_string_lossy();
        let done = match field.cast::<ITextBox>() {
            Ok(field) => field.SetText(&value),
            Err(_) => field
                .cast::<IPasswordBox>()
                .and_then(|field| field.SetPassword(&value)),
        };
        (asked.after)(None);
        done
    }
}

impl IAutomationPeerOverrides_Impl for OurPeer_Impl {
    fn GetPatternCore(&self, patternInterface: PatternInterface) -> Result<IInspectable> {
        // What scrolls a calendar is ours to do: it asks us if it may.
        if self.asked.get().month.is_some() {
            if let Some(own) = self.through()? {
                return self.pattern_through(&own, patternInterface);
            }
        }
        // SAFETY: called from the object's own methods only.
        let (text, password, number) = unsafe {
            (
                self.base.get::<TextBoxAutomationPeer>().is_ok(),
                self.base.get::<PasswordBoxAutomationPeer>().is_ok(),
                self.base.get::<NumberBoxAutomationPeer>().is_ok(),
            )
        };
        match patternInterface {
            // Ours has the value itself, and asks whether the field may be used.
            PatternInterface::Value if text || password => self.asking(),
            PatternInterface::RangeValue if number => {
                self.passing(self.base()?.GetPatternCore(patternInterface)?)
            }
            PatternInterface::SelectionItem if (self.asked.get().selected)().is_some() => {
                self.chosen()
            }
            _ => self.base()?.GetPatternCore(patternInterface),
        }
    }

    fn GetAutomationControlTypeCore(&self) -> Result<AutomationControlType> {
        match self.through()? {
            Some(own) => own.GetAutomationControlType(),
            None => self.base()?.GetAutomationControlTypeCore(),
        }
    }

    fn GetLocalizedControlTypeCore(&self) -> Result<HSTRING> {
        match self.through()? {
            Some(own) => own.GetLocalizedControlType().map(Into::into),
            None => self.base()?.GetLocalizedControlTypeCore().map(Into::into),
        }
    }

    fn GetClassNameCore(&self) -> Result<HSTRING> {
        match self.through()? {
            Some(own) => own.GetClassName().map(Into::into),
            None => self.base()?.GetClassNameCore().map(Into::into),
        }
    }

    /// XAML puts a word of its own before the name of a bar that only shows that
    /// something runs. That it does is told by its having no value.
    fn GetNameCore(&self) -> Result<HSTRING> {
        // SAFETY: called from the object's own methods only.
        if unsafe { self.base.get::<ProgressBarAutomationPeer>() }.is_ok() {
            let name = AutomationProperties::GetName(&self.owner()?)?;
            if !name.is_empty() {
                return Ok(name.into());
            }
        }
        self.base()?.GetNameCore().map(Into::into)
    }

    fn GetChildrenCore(&self) -> Result<IVector<AutomationPeer>> {
        let (peers, alone) = both_of(match self.through()? {
            Some(own) => own.GetChildren()?,
            None => self.base()?.GetChildrenCore()?,
        })?;
        if let Some(own) = self.own.get().upgrade().filter(|_| !alone.is_empty()) {
            let is_first = SAID.with_borrow_mut(|said| {
                said.push((own, alone));
                said.len() == 1
            });
            // XAML makes this one their parent after this call.
            if is_first {
                later(settle_parents);
            }
        }
        Ok(peers)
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
    /// looks for the very one it asks. Another program may ask a part of a
    /// control for longer than that is in the window: it has no place then.
    fn NavigateCore(&self, direction: AutomationNavigationDirection) -> Result<IInspectable> {
        if self.has_left() {
            return Err(GONE.into());
        }
        let own = self.own.get().upgrade();
        match (direction, own) {
            // Above may be XAML's own peer, which names the control's: of a part.
            (
                AutomationNavigationDirection::NextSibling
                | AutomationNavigationDirection::PreviousSibling,
                Some(own),
            ) => (self.base()?.NavigateCore(direction))
                .or_else(|_| own.cast::<IAutomationPeer>()?.Navigate(direction)),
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
        let asked = self.asked.get();
        let month = asked.month.as_ref().filter(|_| asked.part_of.is_some());
        // A day outside the limits.
        if let Some(month) = month.and_then(rc::Weak::upgrade) {
            if !month.allows(&self.owner()?) {
                return Ok(false);
            }
        }
        Ok(self.is_usable()? && self.base()?.IsEnabledCore()?)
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

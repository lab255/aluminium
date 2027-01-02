//! The actions on a widget.

use aluminium_core::inspect::NativeAction;
use aluminium_core::protocol::{
    AccessibilityAction, Date, Key, Modifiers, PointerButton, WidgetId, WidgetKind,
};
use aluminium_windows::line::Focused;
use windows::Win32::UI::Input::KeyboardAndMouse::SetActiveWindow;
use windows_core::Interface;

use super::{said, WinUiTestDriver};
use crate::bindings::{
    CalendarView, CalendarViewDayItem, DependencyObject, FrameworkElementAutomationPeer,
    IAutomationPeer, IAutomationPeerOverrides, IInvokeProvider, IItemsControl, IRadioButtons,
    IRangeValueProvider, ISelectionItemProvider, ISelector, ITextBox, IToggleProvider, IUIElement,
    IValueProvider, PatternInterface, UIElement, VisualTreeHelper,
};
use crate::content::widgets::{self, Widget};
use crate::kinds::calendar::{day_of, moment};
use crate::xaml::Result;

/// The peer that other programs are given for `element`: ours where there is
/// one in the place of the control's own (`xaml::usable`).
pub(super) fn peer(element: &UIElement) -> Result<IAutomationPeerOverrides> {
    let own = FrameworkElementAutomationPeer::CreatePeerForElement(element)?;
    let ours = own.cast::<IAutomationPeer>()?.EventsSource();
    ours.unwrap_or(own).cast()
}

/// What `peer` offers of one kind of action or state. `None`: nothing.
pub(super) fn pattern<T: Interface>(
    peer: &IAutomationPeerOverrides,
    kind: PatternInterface,
) -> Option<T> {
    peer.GetPatternCore(kind).ok()?.cast().ok()
}

impl WinUiTestDriver {
    /// What an assistive client does for `action`: the method of the pattern that
    /// the widget's peer has.
    pub(super) fn ask(
        &self,
        id: WidgetId,
        action: AccessibilityAction,
    ) -> std::result::Result<(), String> {
        let widget = self.widget(id)?;
        let asked = || -> Result<()> {
            let peer = peer(&widget.element)?;
            if action == AccessibilityAction::Press {
                let press = peer.GetPatternCore(PatternInterface::Invoke)?;
                return press.cast::<IInvokeProvider>()?.Invoke();
            }
            let item = peer.GetPatternCore(PatternInterface::SelectionItem)?;
            let item = item.cast::<ISelectionItemProvider>()?;
            match action {
                AccessibilityAction::Select => item.Select(),
                AccessibilityAction::AddToSelection => item.AddToSelection(),
                _ => item.RemoveFromSelection(),
            }
        };
        asked().map_err(|why| format!("{action:?} of {id} is refused: {:?} {why}", why.code()))
    }

    /// Do `action` with widget `id`, as the user would.
    ///
    /// # Errors
    ///
    /// The user could not: the widget is disabled, hidden or behind a dialog,
    /// or it is of a kind that has no such action.
    pub fn try_perform(
        &mut self,
        id: WidgetId,
        action: NativeAction,
    ) -> std::result::Result<(), String> {
        let why = |why: String| format!("{action:?} of {id}: {why}");
        let widget = self.widget(id).map_err(why)?;
        if let NativeAction::Hover(inside) = action {
            return self.hover(id, inside).map_err(why);
        }
        if !widgets::is_usable(&self.content, &widget) {
            return Err(why("the user can do nothing with it now".into()));
        }
        // A user's click makes the window the active one first.
        if let Some(window) = self.content.window(widget.window) {
            // SAFETY: a live window of this thread.
            let _ = unsafe { SetActiveWindow(window.hwnd) };
        }
        self.act(&widget, &action).map_err(why)
    }

    fn act(&mut self, widget: &Widget, action: &NativeAction) -> std::result::Result<(), String> {
        use NativeAction as A;
        use WidgetKind as K;
        let id = widget.id;
        let element = &widget.element;
        match (action, widget.kind) {
            // A press there is not the same as a click.
            (A::Click, K::Surface) if widget.control.offers(AccessibilityAction::Press) => {
                self.click(id)
            }
            (A::Click, K::Surface) => match press(element).map_err(said)? {
                true => Ok(()),
                // It tells assistive technology of no click: the pointer then.
                false => self.click(id),
            },
            (A::Click | A::Toggle, K::Button | K::Checkbox | K::Switch) => {
                match press(element).map_err(said)? {
                    true => Ok(()),
                    false => Err("its peer offers nothing to press".into()),
                }
            }
            (A::SetText(text), K::TextInput | K::SecureInput | K::TextArea) => {
                let peer = peer(element).map_err(said)?;
                pattern::<IValueProvider>(&peer, PatternInterface::Value)
                    .ok_or("its peer has no value")?
                    .SetValue(text)
                    .map_err(said)
            }
            // As an input method commits it, so that the program hears of one text.
            (A::SetText(text), K::CellGrid) => {
                self.compose_text(id, text)?;
                self.commit_composition(id, text)
            }
            // The text in its field is a draft until Return.
            (A::SetText(text), K::NumberInput) => {
                let field = widget.control.focus_part().map_err(said)?;
                let field = field.cast::<ITextBox>().map_err(said)?;
                field.SetText(text).map_err(said)
            }
            (A::Submit, K::TextInput | K::SecureInput | K::NumberInput) => {
                self.press_in(widget, Key::Enter)
            }
            (A::Step(up), K::Slider) => self.press_in(
                widget,
                match up {
                    true => Key::ArrowRight,
                    false => Key::ArrowLeft,
                },
            ),
            (A::Step(up), K::NumberInput) => self.press_in(
                widget,
                match up {
                    true => Key::ArrowUp,
                    false => Key::ArrowDown,
                },
            ),
            (A::SetValue(value), K::Slider | K::NumberInput) => self.set_range(id, *value),
            // What a click on a row of the open list does, which closes it.
            (A::Select(index), K::Select) => {
                let rows = element.cast::<IItemsControl>().and_then(|all| all.Items());
                let count = rows.and_then(|rows| rows.Size()).map_err(said)? as usize;
                if *index >= count {
                    return Err(format!("it has {count} options"));
                }
                let list = element.cast::<ISelector>().map_err(said)?;
                list.SetSelectedIndex(*index as i32).map_err(said)
            }
            (A::Select(index), K::RadioGroup) => {
                let group = element.cast::<IRadioButtons>().map_err(said)?;
                let row = group.ContainerFromIndex(*index as i32);
                let row = row.map_err(|_| "it has no such option".to_string())?;
                let peer = peer(&row).map_err(said)?;
                pattern::<ISelectionItemProvider>(&peer, PatternInterface::SelectionItem)
                    .ok_or("its option's peer cannot be chosen")?
                    .Select()
                    .map_err(said)
            }
            // A time beside it is the core's.
            (A::SetDate(value), K::DatePicker) => self.choose_day(element, value.date),
            (A::Focus, _) if widgets::can_focus(&self.content, id) => self.focus(id),
            (A::Focus, _) => Err("it cannot have the focus".into()),
            (_, kind) => Err(format!("a {kind:?} on WinUI has no such action")),
        }
    }

    /// Turn a calendar to the month of `date`, and choose that day.
    fn choose_day(&mut self, element: &UIElement, date: Date) -> std::result::Result<(), String> {
        let view = element.cast::<CalendarView>().map_err(said)?;
        let turned = moment(date).and_then(|at| view.SetDisplayDate(at));
        turned.map_err(said)?;
        // The elements of its days come with the next layout.
        element
            .cast::<IUIElement>()
            .and_then(|view| view.UpdateLayout())
            .map_err(said)?;
        self.settle();
        let day = element.cast().and_then(|view| day_in(&view, date));
        let day = day.map_err(said)?.ok_or("it does not show that day")?;
        let peer = peer(&day).map_err(said)?;
        pattern::<ISelectionItemProvider>(&peer, PatternInterface::SelectionItem)
            .ok_or("the day's peer cannot be chosen")?
            .Select()
            .map_err(said)
    }

    /// `value` by the peer of a slider, a number field or a surface that is one.
    pub(super) fn set_range(&self, id: WidgetId, value: f64) -> std::result::Result<(), String> {
        let peer = peer(&self.widget(id)?.element).map_err(said)?;
        pattern::<IRangeValueProvider>(&peer, PatternInterface::RangeValue)
            .ok_or_else(|| format!("{id}'s peer has no range"))?
            .SetValue(value)
            .map_err(said)
    }

    pub(super) fn focus(&mut self, id: WidgetId) -> std::result::Result<(), String> {
        if self.focused() == Some(id) {
            return Ok(());
        }
        match self.content.give_focus(id, self.content.by_own_key.get()) {
            Focused::Moved => {}
            _ => return Err("XAML has not loaded it yet".into()),
        }
        self.settle();
        Ok(())
    }

    /// Press `key` in `widget`, which gets the focus for that.
    fn press_in(&mut self, widget: &Widget, key: Key) -> std::result::Result<(), String> {
        self.focus(widget.id)?;
        self.key_press(widget.window, key, Modifiers::NONE)
    }

    /// A click of the real pointer in the middle of it.
    fn click(&mut self, id: WidgetId) -> std::result::Result<(), String> {
        let (window, at) = self.middle_of(id)?;
        let (button, none) = (PointerButton::Primary, Modifiers::NONE);
        self.press_pointer(window, at, button, none)?;
        self.release_pointer(window, at, button, none)
    }
}

/// The element in `inside` that shows `date`.
fn day_in(inside: &DependencyObject, date: Date) -> Result<Option<UIElement>> {
    for i in 0..VisualTreeHelper::GetChildrenCount(inside)? {
        let part = VisualTreeHelper::GetChild(inside, i)?;
        let found = match part.cast::<CalendarViewDayItem>() {
            Ok(day) if day_of(day.Date()?)? == date => Some(day.cast()?),
            Ok(_) => None,
            Err(_) => day_in(&part, date)?,
        };
        if found.is_some() {
            return Ok(found);
        }
    }
    Ok(None)
}

/// What a click does with `element`, by its peer. `false`: it offers nothing
/// like that.
fn press(element: &UIElement) -> Result<bool> {
    let peer = peer(element)?;
    if let Some(invoke) = pattern::<IInvokeProvider>(&peer, PatternInterface::Invoke) {
        return invoke.Invoke().map(|()| true);
    }
    if let Some(toggle) = pattern::<IToggleProvider>(&peer, PatternInterface::Toggle) {
        return toggle.Toggle().map(|()| true);
    }
    let item = pattern::<ISelectionItemProvider>(&peer, PatternInterface::SelectionItem);
    item.map_or(Ok(false), |item| item.Select().map(|()| true))
}

//! `NumberInput`: WinUI's `NumberBox`, with its two arrows beside the text. It
//! reads and shows numbers with a formatter of ours (`Plain`), so that they
//! are the contract's plain decimals in every country.
//!
//! What the user typed is the value after Return, or when the focus goes, and
//! is told before that ([`Control::leaving`]). The control looks at the text
//! itself then, too: whichever comes second finds nothing to do.
//!
//! The control makes no steps: its own would go on from what was typed. An
//! arrow, a key or the wheel tells what was typed, and asks for a turn of its
//! own; the step goes on from the value that the core has then
//! ([`Control::stepped`]).

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};

use aluminium_core::protocol::{Event, Prop, WidgetId};
use aluminium_windows::line::{clamp_range, format_number, step_number, Edit};
use windows_core::{implement_decl, EventRevoker, Interface, HSTRING};
use windows_reference::IReference;

use super::text_input::{edit, is_enter, strip, without_draft};
use super::{bounds, Control, Made, Read, Tell};
use crate::bindings::*;
use crate::handler;
use crate::xaml::local::{later, OneThread};
use crate::xaml::usable::{leave_out_clear_button, number_box, stand_in_buttons, stand_in_parts};
use crate::xaml::Result;

pub struct NumberInput {
    id: WidgetId,
    control: NumberBox,
    tell: Tell,
    /// The value of the last event queued, or written by the core.
    known: Rc<Cell<f64>>,
    /// The value the core has.
    core: Cell<f64>,
    range: Cell<(f64, f64)>,
    step: Cell<f64>,
    /// The values in the queue.
    queued: Cell<u32>,
    /// The box is the core's.
    in_chrome: Cell<bool>,
    /// We write now: what XAML says of it is nothing the user did.
    writing: Cell<bool>,
    /// The part with the text, and what it tells. It comes with the template.
    field: OnceCell<TextBox>,
    events: RefCell<Vec<EventRevoker>>,
    /// An input method composes: what it has is no number yet.
    composing: Cell<bool>,
    /// The text before the composition, and as a cancelled one may leave it.
    before: RefCell<[String; 3]>,
    /// The core wrote during it, and that does not show yet.
    held: Cell<bool>,
    /// The app gave it a menu, which goes before the field's own.
    has_menu: Cell<bool>,
    /// The field's own, while the app's is there.
    own_menu: RefCell<Option<FlyoutBase>>,
}

pub fn make(id: WidgetId, tell: Tell) -> Result<Made<NumberInput>> {
    let me: Rc<OnceCell<Weak<NumberInput>>> = Rc::default();
    let (first, then) = (me.clone(), me.clone());
    // What another program sets counts, and not what is typed or composed.
    let before = move || {
        if let Some(kind) = first.get().and_then(Weak::upgrade) {
            kind.leave_draft();
        }
    };
    let after = move |value| {
        if let Some(kind) = then.get().and_then(Weak::upgrade) {
            kind.given(value);
        }
    };
    let steps = me.clone();
    let step = move || {
        let kind = steps.get().and_then(Weak::upgrade);
        kind.map_or(0.0, |kind| kind.finite_step())
    };
    let control = number_box(tell.says(), before, after, step)?;
    let kind = Rc::new(NumberInput {
        id,
        control,
        tell,
        known: Rc::new(Cell::new(0.0)),
        core: Cell::new(0.0),
        range: Cell::new((0.0, 1.0)),
        step: Cell::new(1.0),
        writing: Cell::new(false),
        field: OnceCell::new(),
        events: RefCell::default(),
        composing: Cell::new(false),
        before: RefCell::default(),
        held: Cell::new(false),
        queued: Cell::new(0),
        in_chrome: Cell::new(false),
        has_menu: Cell::new(false),
        own_menu: RefCell::default(),
    });
    let _ = me.set(Rc::downgrade(&kind));
    let number = kind.control.cast::<INumberBox>()?;
    let plain = INumberFormatter2::from(Plain {
        known: OneThread::new(kind.known.clone()),
    });
    number.SetNumberFormatter(&plain)?;
    number.SetSmallChange(0.0)?;
    number.SetLargeChange(0.0)?;
    number.SetSpinButtonPlacementMode(NumberBoxSpinButtonPlacementMode::Inline)?;
    // The core gives it its width.
    (kind.control.cast::<IFrameworkElement>()?).SetMinWidth(0.0)?;
    kind.show()?;
    let events = kind.listen()?;
    Ok(Made { events, kind })
}

impl Control for NumberInput {
    fn element(&self) -> Result<UIElement> {
        self.control.cast()
    }

    fn in_chrome(&self) -> Result<()> {
        self.in_chrome.set(true);
        strip(&self.control.cast()?)
    }

    fn focus_part(&self) -> Result<UIElement> {
        match self.field.get() {
            Some(field) => field.cast(),
            None => self.element(),
        }
    }

    fn set(&self, prop: Prop) -> Result<Option<Prop>> {
        match prop {
            Prop::Value(value) => {
                self.core.set(value);
                self.known.set(value);
            }
            Prop::Range { min, max } => self.range.set((min, max)),
            Prop::Step(step) => {
                self.step.set(step);
                return Ok(None);
            }
            Prop::FontSize(size) => {
                (self.control.cast::<IControl>()?).SetFontSize(size.into())?;
                return Ok(None);
            }
            Prop::ContextMenu(on) => {
                self.has_menu.set(on);
                self.show_menu()?;
                return Ok(None);
            }
            // WinUI has one size, and the docs say so.
            Prop::ControlSize(_) => return Ok(None),
            other => return Ok(Some(other)),
        }
        self.show()?;
        Ok(None)
    }

    fn read(&self) -> Result<Read> {
        Ok(Read {
            value: Some(self.control.cast::<INumberBox>()?.Value()?),
            ..Read::default()
        })
    }

    fn told(&self, event: &Event) {
        if let Event::ValueChanged { value, .. } = event {
            self.queued.set(self.queued.get().saturating_sub(1));
            self.go_on_from(*value);
        }
    }

    fn stepped(&self, by: f64, held: Option<Prop>) -> Option<Event> {
        if let Some(Prop::Value(value)) = held {
            self.go_on_from(value);
        }
        let (was, (min, max)) = (self.core.get(), bounds(self.range.get()));
        let value = step_number(was, self.finite_step(), by as i32, min, max);
        if value == was {
            return None;
        }
        self.core.set(value);
        // A later value of the user's is what it shows.
        if self.queued.get() == 0 {
            self.known.set(value);
            // It stays as it is if XAML refuses.
            let _ = self.show_value();
        }
        Some(Event::ValueChanged { id: self.id, value })
    }

    /// For each value that is not told.
    fn put_back(&self) -> Result<()> {
        self.queued.set(self.queued.get().saturating_sub(1));
        self.known.set(self.core.get());
        self.show_value()
    }

    fn leaving(&self) -> bool {
        self.commit()
    }

    fn is_composing(&self) -> bool {
        self.composing.get()
    }

    /// As in a text field. What was typed before it stays, and counts when the
    /// focus goes; if nothing was, what the core wrote meanwhile shows.
    fn abandon(&self) -> Result<()> {
        let (true, Some(field)) = (self.composing.replace(false), self.field.get()) else {
            return Ok(());
        };
        let [before, ..] = self.before.borrow().clone();
        self.writes(|| field.cast::<ITextBox>()?.SetText(&before))?;
        self.settle();
        Ok(())
    }

    fn edit(&self, command: Edit) -> Result<()> {
        match self.field.get() {
            Some(field) => edit(&field.cast()?, command),
            None => Ok(()),
        }
    }
}

impl NumberInput {
    fn has_focus(&self) -> bool {
        let state = (self.field.get().map(|field| field.cast::<IUIElement>()))
            .map(|ui| ui.and_then(|ui| ui.FocusState()));
        matches!(state, Some(Ok(state)) if state != FocusState::Unfocused)
    }

    fn listen(self: &Rc<Self>) -> Result<Vec<EventRevoker>> {
        let me = Rc::downgrade(self);
        let changed = self.control.cast::<INumberBox>()?.ValueChanged(handler!(
            move |args: NumberBoxValueChangedEventArgs| {
                if let (Some(me), Ok(value)) = (me.upgrade(), args.NewValue()) {
                    me.changed(value);
                }
            }
        ))?;
        let me = Rc::downgrade(self);
        let loaded = (self.control.cast::<IFrameworkElement>()?).Loaded(handler!(move || {
            if let Some(me) = me.upgrade().filter(|me| me.field.get().is_none()) {
                me.come().expect("the parts of a number box");
            }
        }))?;
        let me = Rc::downgrade(self);
        let key = self.control.cast::<IUIElement>()?.KeyDown(handler!(
            move |args: KeyRoutedEventArgs| {
                if let Some(me) = me.upgrade().filter(|_| is_enter(args)) {
                    me.commit();
                }
            }
        ))?;
        let me = Rc::downgrade(self);
        // Before the control has it.
        let steps = self.control.cast::<IUIElement>()?.PreviewKeyDown(handler!(
            move |args: KeyRoutedEventArgs| {
                let by = match args.Key() {
                    Ok(VirtualKey::Up) => 1.0,
                    Ok(VirtualKey::Down) => -1.0,
                    Ok(VirtualKey::PageUp) => 10.0,
                    Ok(VirtualKey::PageDown) => -10.0,
                    _ => return,
                };
                // While something is composed the key is the input method's.
                if let Some(me) = me.upgrade().filter(|me| !me.is_composing()) {
                    if args.SetHandled(true).is_ok() {
                        me.step(by);
                    }
                }
            }
        ))?;
        Ok(vec![changed, loaded, key, steps])
    }

    /// The field's own menu, or none if the app has one for it.
    fn show_menu(&self) -> Result<()> {
        let Some(field) = self.field.get() else {
            return Ok(());
        };
        let field = field.cast::<IUIElement>()?;
        if self.has_menu.get() {
            // `Err`: it has none, or has given it away already.
            if let Ok(own) = field.ContextFlyout() {
                self.own_menu.replace(Some(own));
            }
            return field.SetContextFlyout(None::<&FlyoutBase>);
        }
        let own = self.own_menu.take();
        own.map_or(Ok(()), |own| field.SetContextFlyout(&own))
    }

    /// The parts have come.
    fn come(self: &Rc<Self>) -> Result<()> {
        let (mut fields, mut buttons) = (Vec::new(), Vec::new());
        parts(&self.control.cast()?, &mut fields, &mut buttons)?;
        let Some(field) = fields.first().cloned() else {
            return Ok(());
        };
        let mut events = Vec::new();
        for button in &buttons {
            let name = button.cast::<IFrameworkElement>()?.Name()?;
            let by = if name.contains("Down") { -1.0 } else { 1.0 };
            let me = Rc::downgrade(self);
            events.push(button.cast::<IButtonBase>()?.Click(handler!(move || {
                if let Some(me) = me.upgrade() {
                    me.step(by);
                }
            }))?);
        }
        // Before the control, which is around it.
        let inside = VisualTreeHelper::GetChild(&self.control.cast::<DependencyObject>()?, 0)?;
        let me = Rc::downgrade(self);
        events.push(inside.cast::<IUIElement>()?.PointerWheelChanged(handler!(
            move |args: PointerRoutedEventArgs| {
                let turned = || -> Result<i32> {
                    let point = args.GetCurrentPoint(None)?;
                    let delta = point.Properties()?.MouseWheelDelta()?;
                    args.SetHandled(delta != 0)?;
                    Ok(delta)
                };
                // As the control does: only with the focus in it. And never under a
                // menu.
                let counts = |me: &Rc<Self>| me.has_focus() && me.tell.is_pointer_free();
                let Some(me) = me.upgrade().filter(counts) else {
                    return;
                };
                if let Ok(delta @ (..=-1 | 1..)) = turned() {
                    me.step(f64::from(delta.signum()));
                }
            }
        ))?);
        let (before, after) = (Rc::downgrade(self), Rc::downgrade(self));
        stand_in_parts(
            &self.control.cast()?,
            fields,
            buttons,
            self.tell.usable(),
            // What another program writes counts, and not the draft it is
            // written over. It is the value at once: nobody confirms it.
            move || {
                if let Some(me) = before.upgrade() {
                    me.leave_draft();
                }
            },
            move || {
                if let Some(me) = after.upgrade() {
                    // Also a text that is the value already, or no number.
                    if !me.commit() {
                        let _ = me.show_value();
                    }
                }
            },
        )?;
        if self.in_chrome.get() {
            leave_out_clear_button(&self.control.cast()?)?;
        }
        stand_in_buttons(&self.control.cast()?, self.tell.usable())?;
        let text = field.cast::<ITextBox>()?;
        let me = Rc::downgrade(self);
        let left = field.cast::<IUIElement>()?.LostFocus(handler!(move || {
            if let Some(me) = me.upgrade() {
                // An input method may tell the end to what has the focus next.
                me.ended();
            }
        }))?;
        let me = Rc::downgrade(self);
        let started = text.TextCompositionStarted(handler!(move || {
            if let Some(me) = me.upgrade() {
                me.started();
            }
        }))?;
        let me = Rc::downgrade(self);
        let ended = text.TextCompositionEnded(handler!(move || {
            if let Some(me) = me.upgrade() {
                me.ended();
            }
        }))?;
        let me = Rc::downgrade(self);
        let selecting =
            text.SelectionChanging(handler!(move |args: TextBoxSelectionChangingEventArgs| {
                // As in a text field, behind a dialog.
                let me = me.upgrade();
                if me.is_some_and(|me| !me.writing.get() && !me.tell.is_unblocked()) {
                    let _ = args.SetCancel(true);
                }
            }))?;
        events.extend([left, started, ended, selecting]);
        self.events.replace(events);
        let _ = self.field.set(field);
        self.show_menu()?;
        self.show()
    }

    /// Range and value, whichever changed: the value comes last.
    fn show(&self) -> Result<()> {
        self.keep_in_range();
        let (min, max) = bounds(self.range.get());
        self.writes(|| {
            let number = self.control.cast::<INumberBox>()?;
            number.SetMinimum(min)?;
            number.SetMaximum(max)
        })?;
        self.show_value()
    }

    /// Silently: the core does the same with what it has.
    fn keep_in_range(&self) {
        let (min, max) = bounds(self.range.get());
        for value in [&*self.known, &self.core] {
            value.set(clamp_range(value.get(), min, max));
        }
    }

    /// The core has `value`. The range may have changed since the user gave it,
    /// and a step starts inside that.
    fn go_on_from(&self, value: f64) {
        let (min, max) = bounds(self.range.get());
        self.core.set(clamp_range(value, min, max));
    }

    /// Another program sets the value: neither what is being composed counts
    /// any more, nor what the core wrote during that.
    fn leave_draft(&self) {
        self.composing.set(false);
        self.held.set(false);
    }

    /// Another program has set `value`, if it could. The control says nothing
    /// of one that it has already, and the core may have written another since.
    fn given(&self, value: Option<f64>) {
        if let Some(value) = value {
            self.changed(value);
        }
        let _ = self.show_value();
    }

    fn started(&self) {
        let Some(field) = self.field.get() else {
            return;
        };
        self.before.replace(without_draft(field, self.typed()));
        self.held.set(false);
        self.composing.set(true);
    }

    /// The composition is over, if there is one. What it leaves counts as
    /// typed; if it changed nothing, what the core wrote meanwhile shows. XAML
    /// may say so before it takes a cancelled draft away.
    fn ended(self: &Rc<Self>) {
        if !self.composing.replace(false) || !self.held.get() {
            return;
        }
        let me = Rc::downgrade(self);
        let then = move || {
            if let Some(me) = me.upgrade() {
                me.settle();
            }
        };
        if !self.is_as_before() && later(then) {
            return;
        }
        self.settle();
    }

    fn is_as_before(&self) -> bool {
        let text = self.typed();
        self.before.borrow().contains(&text)
    }

    /// The text is what the composition has left.
    fn settle(&self) {
        if !self.is_composing() && self.held.get() {
            match self.is_as_before() {
                true => _ = self.show_value(),
                false => self.held.set(false),
            }
        }
    }

    /// The text in the field.
    fn typed(&self) -> String {
        let text = (self.field.get()).and_then(|field| field.cast::<ITextBox>().ok()?.Text().ok());
        text.unwrap_or_default()
    }

    fn finite_step(&self) -> f64 {
        let step = self.step.get();
        if step.is_finite() {
            step
        } else {
            0.0
        }
    }

    /// The user asks for `by` steps: first what was typed, then those.
    fn step(&self, by: f64) {
        if !self.tell.is_unblocked() {
            return;
        }
        // An arrow beside the text ends a composition in it.
        self.composing.set(false);
        self.commit();
        let (id, value) = (self.id, by);
        (self.tell)(Event::AccessibilityAdjusted { id, value });
    }

    /// The value we know, in the control and its text. Not while something is
    /// being composed: that number counts, or this one if it is none.
    fn show_value(&self) -> Result<()> {
        if self.is_composing() {
            self.held.set(true);
            return Ok(());
        }
        self.held.set(false);
        self.writes(|| {
            let number = self.control.cast::<INumberBox>()?;
            number.SetValue(self.known.get())?;
            // Where the value is the same XAML leaves the text as it was typed.
            let Some(field) = self.field.get() else {
                return Ok(());
            };
            let (field, text) = (field.cast::<ITextBox>()?, format_number(self.known.get()));
            match field.Text()? == text {
                true => Ok(()),
                false => field.SetText(&text),
            }
        })
    }

    fn writes(&self, f: impl FnOnce() -> Result<()>) -> Result<()> {
        let was = self.writing.replace(true);
        let done = f();
        self.writing.set(was);
        done
    }

    /// Take what was typed. Whether it was a number, which is told.
    fn commit(&self) -> bool {
        if self.writing.get() || self.is_composing() {
            return false;
        }
        self.settle();
        let text = self.typed();
        if self.field.get().is_none() || text == format_number(self.known.get()) {
            return false;
        }
        let number = number(&text);
        if let Some(number) = number {
            let (min, max) = bounds(self.range.get());
            self.known.set(clamp_range(number, min, max));
        }
        // What is no number goes, silently.
        let _ = self.show_value();
        if number.is_some() {
            self.say();
        }
        number.is_some()
    }

    /// The control has `value` now: what was typed, or from another program. No
    /// number: the text is empty.
    fn changed(&self, value: f64) {
        if self.writing.get() {
            return;
        }
        let was = self.known.get();
        if !value.is_nan() {
            let (min, max) = bounds(self.range.get());
            self.known.set(clamp_range(value, min, max));
        }
        if self.known.get() != value {
            let _ = self.show_value();
        }
        if self.known.get() != was {
            self.say();
        }
    }

    fn say(&self) {
        let (id, value) = (self.id, self.known.get());
        self.queued.set(self.queued.get() + 1);
        (self.tell)(Event::ValueChanged { id, value });
    }
}

/// The number that `text` is, if it is one.
fn number(text: &str) -> Option<f64> {
    let number = text.trim().parse::<f64>().ok();
    number.filter(|number| number.is_finite())
}

/// The text field and the arrows in `element`.
fn parts(
    element: &DependencyObject,
    fields: &mut Vec<TextBox>,
    buttons: &mut Vec<RepeatButton>,
) -> Result<()> {
    for i in 0..VisualTreeHelper::GetChildrenCount(element)? {
        let child = VisualTreeHelper::GetChild(element, i)?;
        if let Ok(field) = child.cast::<TextBox>() {
            fields.push(field);
        } else if let Ok(button) = child.cast::<RepeatButton>() {
            buttons.push(button);
        } else {
            parts(&child, fields, buttons)?;
        }
    }
    Ok(())
}

implement_decl! {
    impl Plain as Plain_Impl: [INumberFormatter2, INumberParser]
}

/// Numbers as the contract writes them. The control's own follows the user's
/// country, where "2.5" may be another number.
struct Plain {
    known: OneThread<Rc<Cell<f64>>>,
}

impl INumberFormatter2_Impl for Plain_Impl {
    fn FormatInt(&self, value: i64) -> Result<HSTRING> {
        Ok(value.to_string().into())
    }

    fn FormatUInt(&self, value: u64) -> Result<HSTRING> {
        Ok(value.to_string().into())
    }

    /// The control rounds first. What it means is the value we know, and the
    /// text has to be read as that again.
    fn FormatDouble(&self, value: f64) -> Result<HSTRING> {
        let known = self.known.get().get();
        let near = (value - known).abs() <= known.abs() * 1e-9;
        let value = if near { known } else { value };
        Ok(format_number(value).into())
    }
}

impl INumberParser_Impl for Plain_Impl {
    fn ParseInt(&self, text: &HSTRING) -> Result<IReference<i64>> {
        none_or(text.to_string_lossy().trim().parse::<i64>().ok())
    }

    fn ParseUInt(&self, text: &HSTRING) -> Result<IReference<u64>> {
        none_or(text.to_string_lossy().trim().parse::<u64>().ok())
    }

    fn ParseDouble(&self, text: &HSTRING) -> Result<IReference<f64>> {
        none_or(number(&text.to_string_lossy()))
    }
}

/// `None` is no object, and no error either.
fn none_or<T>(value: Option<T>) -> Result<IReference<T>>
where
    T: windows_core::RuntimeType + 'static,
    IReference<T>: From<T>,
{
    let value = value.map(IReference::from);
    value.ok_or_else(windows_core::Error::empty)
}

#[cfg(test)]
mod tests {
    use super::number;

    #[test]
    fn a_number_is_a_plain_one() {
        for (text, want) in [
            (" 2.5 ", Some(2.5)),
            ("-3", Some(-3.0)),
            ("2,5", None),
            ("", None),
            ("inf", None),
            ("NaN", None),
            ("1+1", None),
        ] {
            assert_eq!(number(text), want, "{text:?}");
        }
    }
}

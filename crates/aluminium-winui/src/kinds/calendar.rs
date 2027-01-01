//! `DatePicker` in the page: WinUI's `CalendarView`, with one day chosen. The
//! fields for a date or a time are the core's.
//!
//! What the control does of itself and this kind does not want:
//!
//! - **A second click on the chosen day, or Return there, takes the choice
//!   away.** So no click of that day's is told to it, and Return and Space on a
//!   day are ours.
//! - **It has no days outside its limits**, and so cannot show a chosen one
//!   there. Its limits stay as wide as they go, and a day that is ruled out is
//!   blacked out. Never the chosen one: it would not be chosen any more.
//! - **What another program does by UI Automation** goes past dialogs, and a
//!   day is called by its number alone. The calendar, its days and what scrolls
//!   between the two have peers of ours (`xaml/usable.rs`), and each day its
//!   whole date for a name.
//!
//! WinRT has moments, the protocol days: `moment` and `day_of` go between
//! them by the zone that the control shows them in.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use aluminium_core::metrics::{CalendarLocale, Weekday};
use aluminium_core::protocol::{
    Date, DateStyle, DateTime as Value, Event, Key, Modifiers, Prop, WidgetId,
};
use aluminium_windows::line::{calendar_locale, FocusedKey};
use windows_core::Interface;

use super::text_input::is_plain;
use super::{Control, Made, Read, Tell};
use crate::bindings::*;
use crate::handler;
use crate::xaml::usable::{self, Month};
use crate::xaml::Result;

/// The size that shows six weeks whole.
pub(crate) const SIZE: (f32, f32) = (300.0, 352.0);

/// More of them than this, and those that show no day are let go of.
const ENOUGH: usize = 128;

pub struct InPage {
    id: WidgetId,
    tell: Tell,
    view: CalendarView,
    /// The elements of the days. They change their days as the user scrolls.
    days: RefCell<Vec<Rc<Day>>>,
    /// The value both sides know, as the core has it.
    known: Cell<Value>,
    /// The one the core has heard of, or has set.
    told: Cell<Value>,
    limits: Cell<(Option<Date>, Option<Date>)>,
    /// The value in words.
    words: RefCell<String>,
    locale: RefCell<CalendarLocale>,
    /// We change the choice: what the control says of it meanwhile is nobody's.
    writing: Cell<bool>,
}

/// An element, and the day it shows now.
struct Day {
    item: CalendarViewDayItem,
    shows: Cell<Option<Date>>,
}

pub fn make(id: WidgetId, tell: Tell) -> Result<Made<InPage>> {
    let view = CalendarView::new()?;
    view.SetCalendarIdentifier(GREGORIAN)?;
    view.SetSelectionMode(CalendarViewSelectionMode::Single)?;
    let (first, last) = ends();
    view.SetMinDate(moment(first)?)?;
    view.SetMaxDate(moment(last)?)?;
    let kind = Rc::new(InPage {
        id,
        tell,
        view,
        days: RefCell::default(),
        known: Cell::new(Value::UNIX_EPOCH),
        told: Cell::new(Value::UNIX_EPOCH),
        limits: Cell::default(),
        words: RefCell::default(),
        locale: RefCell::new(calendar_locale()),
        writing: Cell::new(false),
    });
    kind.speak()?;
    let element = kind.element()?;
    usable::stand_in_calendar(&element, kind.tell.usable(), kind.month())?;
    Ok(Made {
        events: kind.listen()?,
        kind,
    })
}

const GREGORIAN: &str = "GregorianCalendar";

/// The first and the last day that the control can show.
fn ends() -> (Date, Date) {
    let day = |year, month, day| Date::new(year, month, day).expect("a real date");
    (day(1, 1, 1), day(9999, 12, 31))
}

/// The user's zone, as the control reads it.
fn clock() -> Result<Calendar> {
    let clock = Calendar::new()?;
    clock.ChangeCalendarSystem(GREGORIAN)?;
    clock.ChangeClock("24HourClock")?;
    Ok(clock)
}

/// The noon of `date`, which no change of the clock comes near.
pub(crate) fn moment(date: Date) -> Result<DateTime> {
    let clock = clock()?;
    // No part of a second, and a day that every month has.
    clock.SetDateTime(DateTime { universal_time: 0 })?;
    clock.SetDay(1)?;
    clock.SetYear(date.year)?;
    clock.SetMonth(date.month.into())?;
    clock.SetDay(date.day.into())?;
    clock.SetHour(12)?;
    clock.SetMinute(0)?;
    clock.SetSecond(0)?;
    clock.GetDateTime()
}

pub(crate) fn day_of(moment: DateTime) -> Result<Date> {
    let clock = clock()?;
    clock.SetDateTime(moment)?;
    let (month, day) = (clock.Month()? as u8, clock.Day()? as u8);
    Ok(Date::new(clock.Year()?, month, day).expect("a day of the calendar"))
}

fn is_focused(element: &impl Interface) -> bool {
    let state = (element.cast::<IUIElement>()).and_then(|element| element.FocusState());
    state.is_ok_and(|state| state != FocusState::Unfocused)
}

/// The names of the week's days in one line each: in a width that is given they
/// wrap, and take the last week's room.
fn unwrap_names(inside: &DependencyObject) -> Result<()> {
    for i in 0..VisualTreeHelper::GetChildrenCount(inside)? {
        let part = VisualTreeHelper::GetChild(inside, i)?;
        let named = part.cast::<IFrameworkElement>()?.Name()?;
        match part.cast::<TextBlock>() {
            Ok(text) if named.to_string().starts_with("WeekDay") => {
                text.SetTextWrapping(TextWrapping::NoWrap)?;
            }
            _ => unwrap_names(&part)?,
        }
    }
    Ok(())
}

impl Control for InPage {
    fn element(&self) -> Result<UIElement> {
        self.view.cast()
    }

    /// The day that is chosen, where it shows: the arrows start there.
    fn focus_part(&self) -> Result<UIElement> {
        match self.element_of(self.shown()) {
            Some(day) => day.item.cast(),
            None => self.element(),
        }
    }

    fn set(&self, prop: Prop) -> Result<Option<Prop>> {
        match prop {
            Prop::DateValue(value) => {
                self.known.set(value);
                self.told.set(value);
                self.show(true)?;
            }
            Prop::DateLimits { min, max } => {
                let day = |limit: Option<Value>| limit.map(|limit| limit.date);
                self.limits.set((day(min), day(max)));
                self.mark()?;
            }
            Prop::Text(words) => _ = self.words.replace(words),
            // A time beside it is the core's.
            Prop::DateParts(_) | Prop::DateStyle(DateStyle::Calendar) => {}
            // WinUI has one size, and the docs say so.
            Prop::ControlSize(_) => {}
            other => return Ok(Some(other)),
        }
        Ok(None)
    }

    fn read(&self) -> Result<Read> {
        Ok(Read {
            text: self.chosen()?.map(|date| date.to_string()),
            ..Read::default()
        })
    }

    fn told(&self, event: &Event) {
        if let Event::DateChanged { value, .. } = event {
            self.told.set(*value);
        }
    }

    fn put_back(&self) -> Result<()> {
        self.known.set(self.told.get());
        self.show(true)
    }

    fn region(&self) -> Result<()> {
        let locale = calendar_locale();
        if *self.locale.borrow() == locale {
            return Ok(());
        }
        self.locale.replace(locale);
        self.speak()?;
        // Another language may show another month.
        self.view.SetDisplayDate(moment(self.shown())?)
    }

    /// The keys that move among the days, the months and the buttons are the
    /// control's. Return on a day goes on.
    fn own_key(&self, key: Key, modifiers: Modifiers) -> Option<FocusedKey> {
        let plain = modifiers.is_empty();
        match key {
            Key::Enter if plain && self.focused().is_some() => Some(FocusedKey::ThenContinue),
            Key::Enter if plain && !is_focused(&self.view) => Some(FocusedKey::Consumed),
            Key::Space if plain => Some(FocusedKey::Consumed),
            Key::ArrowLeft
            | Key::ArrowRight
            | Key::ArrowUp
            | Key::ArrowDown
            | Key::Home
            | Key::End
            | Key::PageUp
            | Key::PageDown
                if plain || modifiers == Modifiers::CONTROL =>
            {
                Some(FocusedKey::Consumed)
            }
            _ => None,
        }
    }
}

impl Month for InPage {
    fn words(&self) -> String {
        self.words.borrow().clone()
    }

    fn allows(&self, day: &UIElement) -> bool {
        self.day(day).is_some_and(|date| self.is_allowed(date))
    }

    fn choose(&self, day: &UIElement) -> Result<()> {
        match self.day(day) {
            Some(date) => self.take(date),
            None => Ok(()),
        }
    }
}

impl InPage {
    fn month(self: &Rc<Self>) -> Weak<dyn Month> {
        let me: Weak<Self> = Rc::downgrade(self);
        me
    }

    fn listen(self: &Rc<Self>) -> Result<Vec<windows_core::EventRevoker>> {
        let element = self.view.cast::<IUIElement>()?;
        let me = Rc::downgrade(self);
        let changing = self.view.CalendarViewDayItemChanging(handler!(
            move |args: CalendarViewDayItemChangingEventArgs| {
                if let Some(me) = me.upgrade() {
                    me.turned(args, me.month()).expect("a day of a calendar");
                }
            }
        ))?;
        let me = Rc::downgrade(self);
        let chosen = self.view.SelectedDatesChanged(handler!(move || {
            if let Some(me) = me.upgrade().filter(|me| !me.writing.get()) {
                me.picked().expect("the choice of a calendar");
            }
        }))?;
        let me = Rc::downgrade(self);
        let key = element.PreviewKeyDown(handler!(move |args: KeyRoutedEventArgs| {
            if let Some(me) = me.upgrade() {
                me.key(args).expect("a key of a calendar");
            }
        }))?;
        let me = Rc::downgrade(self);
        let pressed = element.PointerPressed(handler!(move |args: PointerRoutedEventArgs| {
            if let Some(me) = me.upgrade() {
                me.pressed(args).expect("a press on a calendar");
            }
        }))?;
        let me = Rc::downgrade(self);
        let are_in = Cell::new(false);
        // Its template is there then.
        let loaded = (self.view.cast::<IFrameworkElement>()?).Loaded(handler!(move || {
            if let Some(me) = me.upgrade().filter(|_| !are_in.replace(true)) {
                (me.element())
                    .and_then(|view| {
                        usable::stand_in_buttons(&view, me.tell.usable())?;
                        usable::stand_in_scrolls(&view, me.tell.usable())
                    })
                    .and_then(|()| unwrap_names(&me.view.cast()?))
                    .expect("the parts of a calendar");
            }
        }))?;
        Ok(vec![changing, chosen, key, pressed, loaded])
    }

    /// The language of the names, and the day a week starts with.
    fn speak(&self) -> Result<()> {
        let (language, first) = {
            let locale = self.locale.borrow();
            (locale.language.clone(), locale.first_weekday)
        };
        // One that is no language leaves the last one.
        let _ = self
            .view
            .cast::<IFrameworkElement>()?
            .SetLanguage(&language);
        self.view.SetFirstDayOfWeek(match first {
            Weekday::Monday => DayOfWeek::Monday,
            Weekday::Tuesday => DayOfWeek::Tuesday,
            Weekday::Wednesday => DayOfWeek::Wednesday,
            Weekday::Thursday => DayOfWeek::Thursday,
            Weekday::Friday => DayOfWeek::Friday,
            Weekday::Saturday => DayOfWeek::Saturday,
            _ => DayOfWeek::Sunday,
        })?;
        for (day, date) in self.showing() {
            self.name(&day, date)?;
        }
        Ok(())
    }

    fn name(&self, day: &Day, date: Date) -> Result<()> {
        let name = self.locale.borrow().long_date(date);
        AutomationProperties::SetName(&day.item.cast::<DependencyObject>()?, &name)
    }

    /// The value's day, or the nearest one the control has.
    fn shown(&self) -> Date {
        let (first, last) = ends();
        self.known.get().date.clamp(first, last)
    }

    fn is_allowed(&self, date: Date) -> bool {
        let (min, max) = self.limits.get();
        min.is_none_or(|min| date >= min) && max.is_none_or(|max| date <= max)
    }

    /// The elements that show a day now, to call them with nothing borrowed.
    fn showing(&self) -> Vec<(Rc<Day>, Date)> {
        let days = self.days.borrow();
        let all = days.iter();
        all.filter_map(|day| Some((day.clone(), day.shows.get()?)))
            .collect()
    }

    fn element_of(&self, date: Date) -> Option<Rc<Day>> {
        let mut all = self.showing().into_iter();
        all.find(|(_, shows)| *shows == date).map(|(day, _)| day)
    }

    /// The day that has the focus.
    fn focused(&self) -> Option<Date> {
        let mut all = self.showing().into_iter();
        all.find(|(day, _)| is_focused(&day.item))
            .map(|(_, date)| date)
    }

    /// The day that `element` shows now.
    fn day(&self, element: &UIElement) -> Option<Date> {
        let item = element.cast::<CalendarViewDayItem>().ok()?;
        let days = self.days.borrow();
        days.iter().find(|day| day.item == item)?.shows.get()
    }

    fn chosen(&self) -> Result<Option<Date>> {
        let chosen = self.view.SelectedDates()?;
        match chosen.Size()? {
            0 => Ok(None),
            _ => day_of(chosen.GetAt(0)?).map(Some),
        }
    }

    /// An element shows another day, or none any more.
    fn turned(
        &self,
        args: &CalendarViewDayItemChangingEventArgs,
        month: Weak<dyn Month>,
    ) -> Result<()> {
        let item = args.Item()?;
        let known = {
            let days = self.days.borrow();
            days.iter().find(|day| day.item == item).cloned()
        };
        if args.InRecycleQueue()? {
            if let Some(day) = known {
                day.shows.set(None);
            }
            return Ok(());
        }
        let date = day_of(item.Date()?)?;
        let day = match known {
            Some(day) => day,
            None => {
                let (element, view) = (item.cast()?, self.element()?);
                usable::stand_in_day(&element, &view, self.tell.usable(), month)?;
                self.add(item)
            }
        };
        day.shows.set(Some(date));
        self.name(&day, date)?;
        self.mark_day(&day, date)
    }

    fn add(&self, item: CalendarViewDayItem) -> Rc<Day> {
        let day = Rc::new(Day {
            item,
            shows: Cell::new(None),
        });
        let gone = {
            let mut days = self.days.borrow_mut();
            let (kept, gone) = match days.len() < ENOUGH {
                true => (days.split_off(0), Vec::new()),
                false => days.drain(..).partition(|day| day.shows.get().is_some()),
            };
            *days = kept;
            days.push(day.clone());
            gone
        };
        drop::<Vec<Rc<Day>>>(gone); // with nothing borrowed
        day
    }

    /// Show the value as the choice, and its month with `turn`.
    fn show(&self, turn: bool) -> Result<()> {
        let date = self.shown();
        if self.chosen()? != Some(date) {
            // It cannot be chosen while it is ruled out.
            if let Some(day) = self.element_of(date) {
                day.item.SetIsBlackout(false)?;
            }
            let (at, chosen) = (moment(date)?, self.view.SelectedDates()?);
            self.writing.set(true);
            let written = match chosen.Size() {
                Ok(0) => chosen.Append(at),
                _ => chosen.SetAt(0, at),
            };
            self.writing.set(false);
            written?;
            if turn {
                self.view.SetDisplayDate(at)?;
            }
        }
        self.mark()
    }

    /// Mark the days by what the user can do with them.
    fn mark(&self) -> Result<()> {
        (self.showing().iter()).try_for_each(|(day, date)| self.mark_day(day, *date))
    }

    fn mark_day(&self, day: &Day, date: Date) -> Result<()> {
        let is_chosen = date == self.shown();
        let out = !is_chosen && !self.is_allowed(date);
        if day.item.IsBlackout()? != out {
            day.item.SetIsBlackout(out)?;
        }
        // A click would end the choice.
        let element = day.item.cast::<IUIElement>()?;
        if element.IsTapEnabled()? == is_chosen {
            element.SetIsTapEnabled(!is_chosen)?;
        }
        Ok(())
    }

    /// The user chose in the control itself.
    fn picked(&self) -> Result<()> {
        match self.chosen()? {
            Some(date) if self.is_allowed(date) => self.take(date),
            // What had begun on a day before it was the chosen one.
            _ => self.show(false),
        }
    }

    /// The user chose `date`.
    fn take(&self, date: Date) -> Result<()> {
        let was = self.known.get();
        if date != self.shown() {
            self.known.set(Value::new(date, was.time));
            let (id, value) = (self.id, self.known.get());
            (self.tell)(Event::DateChanged { id, value });
        }
        self.show(false)
    }

    /// Return and Space on a day.
    fn key(&self, args: &KeyRoutedEventArgs) -> Result<()> {
        let key = args.Key()?;
        let ours = matches!(key, VirtualKey::Enter | VirtualKey::Space) && is_plain();
        let Some(date) = self.focused().filter(|_| ours) else {
            return Ok(());
        };
        args.SetHandled(true)?;
        if self.is_allowed(date) {
            self.take(date)?;
        }
        if key == VirtualKey::Enter {
            (self.tell)(Event::Submitted { id: self.id });
        }
        Ok(())
    }

    /// A press on a day gives it the focus at once, also the chosen one: the
    /// control does that with the choice, and the core would hear of the choice
    /// first.
    fn pressed(&self, args: &PointerRoutedEventArgs) -> Result<()> {
        for (day, _) in self.showing() {
            let at = args
                .cast::<IPointerRoutedEventArgs>()?
                .GetCurrentPoint(&day.item.cast::<UIElement>()?)?
                .cast::<IPointerPoint>()?
                .Position()?;
            let sized = day.item.cast::<IFrameworkElement>()?;
            let is_in = |at: f32, length: f64| at >= 0.0 && f64::from(at) < length;
            if is_in(at.x, sized.ActualWidth()?) && is_in(at.y, sized.ActualHeight()?) {
                day.item.cast::<IUIElement>()?.Focus(FocusState::Pointer)?;
                break;
            }
        }
        Ok(())
    }
}

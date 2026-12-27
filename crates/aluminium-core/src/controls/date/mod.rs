//! Date and time pickers (`WAVE6.md` §4): a field with a segment per part
//! and a pop-up calendar, or a month calendar in the page.
//!
//! One state, [`Picker`](state::Picker), holds the value being edited, the
//! limits and the locale; the field ([`field`]) and the calendar
//! ([`calendar`]) are two views of it. What a segment holds while the user
//! types is [`model`], which knows no views; what a locale calls things is
//! [`locale`].
//!
//! A picker is the platform's own control where the backend has one that
//! does all the app asks for ([`native`]), and drawn where it has not, under
//! a kit theme and with `.control_style(ControlStyle::Themed)`. Which of the
//! two is decided as it mounts, from the options it was given; the state
//! behind both is the same.

mod calendar;
mod field;
mod locale;
mod model;
mod native;
mod state;

#[cfg(test)]
mod native_tests;
#[cfg(test)]
mod tests;

pub(crate) use locale::Patterns;
pub use locale::{CalendarNames, CalendarWords};

use super::dispatch::{by_tier, current_capabilities, Common};
use super::state::Model;
use super::Tier;
use crate::metrics::{CalendarLocale, Weekday};
use crate::protocol::{ControlSize, Date, DateParts, DateTime, Prop, Time};
use crate::reactive::Signal;
use crate::style::Dim;
use crate::theme::ControlStyle;
use crate::view::{
    Element, ElementKind, IntoReactive, Reactive, ScopedControl, ScopedView, View, ViewNode,
};
use std::ops::RangeInclusive;
use std::rc::Rc;

/// How a date picker looks.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum DatePickerStyle {
    /// A field; the choice may follow the platform later. The default.
    #[default]
    Automatic,
    /// A field with a segment per part, and a button that opens a
    /// calendar when it has a date.
    Field,
    /// A month calendar in the page, above a field for the time when it
    /// has one. A time alone has no calendar: it is a field.
    Calendar,
}

/// When a picker writes the user's value to its signal.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum DateCommit {
    /// At each change that makes a date the user may choose. The default.
    #[default]
    OnChange,
    /// When the picker loses the focus, Return is pressed in it, or its
    /// pop-up calendar closes.
    OnEnd,
}

/// Days that cannot be chosen, as plain data.
#[derive(Clone, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub enum DisabledDays {
    /// These days of every week.
    Weekdays(Vec<Weekday>),
    /// These days.
    Dates(Vec<Date>),
    /// The days any of these names: weekends and holidays.
    AnyOf(Vec<DisabledDays>),
}

impl Default for DisabledDays {
    /// None.
    fn default() -> Self {
        DisabledDays::Dates(Vec::new())
    }
}

impl DisabledDays {
    /// Whether it names no day at all.
    fn is_empty(&self) -> bool {
        match self {
            DisabledDays::Weekdays(days) => days.is_empty(),
            DisabledDays::Dates(dates) => dates.is_empty(),
            DisabledDays::AnyOf(all) => all.iter().all(DisabledDays::is_empty),
        }
    }

    /// Whether `date` is one of them.
    pub fn contains(&self, date: Date) -> bool {
        match self {
            DisabledDays::Weekdays(days) => days.contains(&date.weekday()),
            DisabledDays::Dates(dates) => dates.contains(&date),
            DisabledDays::AnyOf(all) => all.iter().any(|d| d.contains(date)),
        }
    }
}

/// Values and closures as builder arguments, for this module's types (see
/// `view::value`).
macro_rules! into_reactive_for {
    ($($ty:ty),* $(,)?) => {$(
        impl IntoReactive<$ty> for $ty {
            fn into_reactive(self) -> Reactive<$ty> {
                Reactive::Static(self)
            }
        }
        impl<F: Fn() -> $ty + 'static> IntoReactive<$ty> for F {
            fn into_reactive(self) -> Reactive<$ty> {
                Reactive::Dynamic(Rc::new(self))
            }
        }
    )*};
}

into_reactive_for!(
    Date,
    Time,
    DateTime,
    RangeInclusive<Date>,
    RangeInclusive<Time>,
    RangeInclusive<DateTime>,
    DisabledDays,
    CalendarLocale,
);

/// The props [`DatePicker`], [`TimePicker`] and [`DateTimePicker`] share.
#[derive(Clone)]
#[non_exhaustive]
pub struct DatePickerProps {
    /// The value; `None` is an [optional](DatePicker::optional) picker's
    /// empty value. A picker without a date ignores the date, and one
    /// without a time the time.
    pub value: Reactive<Option<DateTime>>,
    /// The parts it shows and edits.
    pub parts: DateParts,
    pub style: DatePickerStyle,
    /// Whether a time has seconds.
    pub seconds: bool,
    /// The least and greatest value the user may choose.
    pub min: Reactive<Option<DateTime>>,
    pub max: Reactive<Option<DateTime>>,
    pub disabled_days: Reactive<DisabledDays>,
    /// The first day of the week; `None` is the locale's.
    pub first_weekday: Option<Weekday>,
    /// How dates are written; `None` is the user's own, from the system.
    pub locale: Option<Reactive<CalendarLocale>>,
    pub commit: DateCommit,
    /// Whether choosing a day closes the pop-up calendar; `None` closes
    /// it unless there is a time to set too.
    pub closes_on_choice: Option<bool>,
    pub week_numbers: bool,
    /// Whether the user can empty it.
    pub optional: bool,
    /// The title of an empty picker; `None` is the locale's "No date".
    pub empty_label: Option<Reactive<String>>,
    pub size: ControlSize,
    pub enabled: Reactive<bool>,
    /// The tier asked for: the theme's unless set. A picker the backend has
    /// no native control for is drawn whatever it says.
    pub control_style: Option<ControlStyle>,
}

impl DatePickerProps {
    /// An enabled, regular-size picker of `parts` showing `value`, with
    /// every option at its default.
    pub fn new(parts: DateParts, value: impl Fn() -> Option<DateTime> + 'static) -> Self {
        DatePickerProps {
            value: Reactive::Dynamic(Rc::new(value)),
            parts,
            style: DatePickerStyle::Automatic,
            seconds: false,
            min: Reactive::Static(None),
            max: Reactive::Static(None),
            disabled_days: Reactive::Static(DisabledDays::default()),
            first_weekday: None,
            locale: None,
            commit: DateCommit::OnChange,
            closes_on_choice: None,
            week_numbers: false,
            optional: false,
            empty_label: None,
            size: ControlSize::Regular,
            enabled: Reactive::Static(true),
            control_style: None,
        }
    }

    fn has_date(&self) -> bool {
        matches!(self.parts, DateParts::Date | DateParts::DateAndTime)
    }

    fn has_time(&self) -> bool {
        !matches!(self.parts, DateParts::Date)
    }
}

/// What the builders share: the props, and an element that carries the
/// common parts (layout, focus, accessibility) as any control's does.
struct Builder {
    props: DatePickerProps,
    model: Model,
    el: Box<Element>,
    /// Write the user's value to the signal.
    write: Rc<dyn Fn(Option<DateTime>)>,
    /// Then tell the app.
    on_change: Option<Rc<dyn Fn(Option<DateTime>)>>,
}

impl Builder {
    fn new(
        props: DatePickerProps,
        model: Model,
        write: impl Fn(Option<DateTime>) + 'static,
    ) -> Self {
        Builder {
            props,
            model,
            el: Box::new(Element::new(ElementKind::Surface)),
            write: Rc::new(write),
            on_change: None,
        }
    }

    fn view(self) -> View {
        let is_field = !self.props.has_date() || self.props.style != DatePickerStyle::Calendar;
        // Laid out in a form as the text entry it reads as, but never
        // narrower than its parts: a surface, not a text input.
        let control = is_field.then_some((
            ScopedControl::DateField,
            crate::view::GivenWidth::App(self.el.style.width),
        ));
        View {
            place: None,
            node: ViewNode::Scoped(ScopedView {
                told: None,
                shape: crate::view::ViewShape::Unknown,
                build: Box::new(move || {
                    let Builder {
                        props,
                        model,
                        el,
                        write,
                        on_change,
                    } = self;
                    let test_id = el.props.iter().find_map(|p| match p {
                        Prop::AccessibilityIdentifier(id) => Some(id.clone()),
                        _ => None,
                    });
                    let caps = current_capabilities();
                    let native = native::style_for(&props, &caps);
                    let explicit = props.control_style;
                    let build = move |tier: Tier, mut el: Box<Element>| {
                        state::build(
                            props.clone(),
                            native.filter(|_| tier == Tier::Native),
                            model,
                            Common::take(&mut el),
                            test_id.clone(),
                            write.clone(),
                            on_change.clone(),
                        )
                    };
                    match native {
                        None => build(Tier::Themed, el),
                        Some(_) => by_tier(el, explicit, build, move |theme| {
                            native::tier(explicit, theme, &caps)
                        }),
                    }
                }),
                scope: None,
                control,
                inline: None,
            }),
        }
    }
}

/// `limit`'s value as a date and time.
fn lift<T: 'static>(
    limit: Reactive<T>,
    to: impl Fn(T) -> DateTime + 'static,
) -> Reactive<Option<DateTime>> {
    match limit {
        Reactive::Static(v) => Reactive::Static(Some(to(v))),
        Reactive::Dynamic(f) => Reactive::Dynamic(Rc::new(move || Some(to(f())))),
    }
}

/// Both ends of `range`, each as a limit.
fn ends<T: Clone + 'static>(
    range: Reactive<RangeInclusive<T>>,
    first: impl Fn(T) -> DateTime + 'static,
    last: impl Fn(T) -> DateTime + 'static,
) -> (Reactive<Option<DateTime>>, Reactive<Option<DateTime>>) {
    match range {
        Reactive::Static(r) => {
            let (a, b) = r.into_inner();
            (
                Reactive::Static(Some(first(a))),
                Reactive::Static(Some(last(b))),
            )
        }
        Reactive::Dynamic(f) => {
            let g = f.clone();
            (
                Reactive::Dynamic(Rc::new(move || Some(first(f().start().clone())))),
                Reactive::Dynamic(Rc::new(move || Some(last(g().end().clone())))),
            )
        }
    }
}

const FIRST: Time = match Time::new(0, 0, 0) {
    Ok(t) => t,
    Err(_) => unreachable!(),
};
const LAST: Time = match Time::new(23, 59, 59) {
    Ok(t) => t,
    Err(_) => unreachable!(),
};

/// The date a time alone is kept on. Never shown.
const TIMES_DATE: Date = DateTime::UNIX_EPOCH.date;

fn day_start(date: Date) -> DateTime {
    DateTime::new(date, FIRST)
}

fn day_end(date: Date) -> DateTime {
    DateTime::new(date, LAST)
}

fn time_alone(time: Time) -> DateTime {
    DateTime::new(TIMES_DATE, time)
}

fn itself(at: DateTime) -> DateTime {
    at
}

/// A picker as its composite kind builds it (`tree::composite`): from props,
/// and reporting the user's value to `write`.
pub(crate) fn from_props(
    props: DatePickerProps,
    client: crate::runtime::tree::NodeId,
    label: Option<String>,
    focus: &crate::view::FocusHandle,
    write: impl Fn(Option<DateTime>) + 'static,
) -> View {
    let mut builder = Builder::new(props, Model::Client(client), write);
    if let Some(label) = label {
        builder.el.push_static_prop(Prop::AccessibilityLabel(label));
    }
    builder.el.interaction.focus_handle = Some(focus.clone());
    builder.el.interaction.client = Some(client);
    builder.view()
}

/// The methods every picker has.
macro_rules! common_methods {
    ($ty:ident, $value:ty, $first:expr, $last:expr) => {
        impl $ty {
            /// The least and greatest value the user may choose. One
            /// typed or stepped past them is brought back when the picker
            /// loses the focus or on Return; one the **app** sets is shown
            /// as it is. Every year from 1 to 9999 unless set. A value, a
            /// closure or a signal.
            pub fn range(mut self, range: impl IntoReactive<RangeInclusive<$value>>) -> Self {
                let (min, max) = ends(range.into_reactive(), $first, $last);
                self.inner.props.min = min;
                self.inner.props.max = max;
                self
            }
            /// The least value the user may choose (see
            /// [`range`](Self::range)).
            pub fn from(mut self, min: impl IntoReactive<$value>) -> Self {
                self.inner.props.min = lift(min.into_reactive(), $first);
                self
            }
            /// The greatest value the user may choose (see
            /// [`range`](Self::range)).
            pub fn until(mut self, max: impl IntoReactive<$value>) -> Self {
                self.inner.props.max = lift(max.into_reactive(), $last);
                self
            }
            /// How the picker writes dates and what it calls things,
            /// instead of the user's own system settings, which it
            /// otherwise follows.
            pub fn locale(mut self, locale: impl IntoReactive<CalendarLocale>) -> Self {
                self.inner.props.locale = Some(locale.into_reactive());
                self
            }
            /// When the signal changes: at each valid change unless set.
            pub fn commit(mut self, commit: DateCommit) -> Self {
                self.inner.props.commit = commit;
                self
            }
            /// Enable or disable: a `bool`, a closure or a signal.
            /// Disabling closes an open calendar without a choice.
            pub fn enabled(mut self, enabled: impl IntoReactive<bool>) -> Self {
                self.inner.props.enabled = enabled.into_reactive();
                self
            }
            /// Hide the picker without destroying it. Hiding closes an
            /// open calendar without a choice.
            pub fn hidden(mut self, hidden: impl IntoReactive<bool>) -> Self {
                self.inner.el.interaction.hidden = Some(hidden.into_reactive());
                self
            }
            pub fn control_size(mut self, size: ControlSize) -> Self {
                self.inner.props.size = size;
                self
            }
            /// Which tier draws it, instead of the theme's: `Themed`
            /// draws it on every platform. `Native` (and the default,
            /// under a theme without a look of its own) is the platform's
            /// control where that does all the picker's options ask for:
            /// `NSDatePicker` on macOS, `GtkCalendar` for a calendar in
            /// the page on Linux. It is drawn with `locale`,
            /// `first_weekday`, `disabled_days`, `week_numbers`,
            /// `closes_on_choice`, `commit(DateCommit::OnEnd)` in a field,
            /// seconds beside a date in a field, and on Linux with a
            /// range.
            pub fn control_style(mut self, style: ControlStyle) -> Self {
                self.inner.props.control_style = Some(style);
                self
            }
            /// The accessible name of the whole picker (a
            /// [`Field`](crate::components::content::Field)'s label
            /// unless set).
            pub fn a11y_label(mut self, label: impl IntoReactive<String>) -> Self {
                self.inner.el.push_reactive(label, Prop::AccessibilityLabel);
                self
            }
            /// A stable identifier for UI tests. Its parts get theirs
            /// from it: `due.day`, `due.month`, `due.year`, `due.hour`,
            /// `due.minute`, `due.second`, `due.period`, `due.open`,
            /// `due.calendar`, `due.previous`, `due.next`, `due.clear`,
            /// `due.empty`, and a calendar's days by their dates:
            /// `due.2026-12-15`.
            pub fn test_id(mut self, id: impl Into<String>) -> Self {
                self.inner
                    .el
                    .push_static_prop(Prop::AccessibilityIdentifier(id.into()));
                self
            }
            /// Bind a focus handle: focusing it goes to the first
            /// segment, or to the calendar's day.
            pub fn focus_handle(mut self, handle: &crate::view::FocusHandle) -> Self {
                self.inner.el.interaction.focus_handle = Some(handle.clone());
                self
            }
            /// Take the focus when created.
            pub fn autofocus(mut self) -> Self {
                self.inner.el.interaction.autofocus = true;
                self
            }
            /// Grow along the parent's main axis.
            pub fn grow(mut self) -> Self {
                self.inner.el.style.flex_grow = 1.0;
                self
            }
            /// A fixed width in points.
            pub fn width(mut self, width: f32) -> Self {
                self.inner.el.style.width = Dim::Px(width);
                self
            }
        }

        impl From<$ty> for View {
            fn from(p: $ty) -> View {
                p.inner.view()
            }
        }
    };
}

/// The methods of a picker that has a date.
macro_rules! date_methods {
    ($ty:ident) => {
        impl $ty {
            /// A field with a pop-up calendar, or a month in the page.
            pub fn style(mut self, style: DatePickerStyle) -> Self {
                self.inner.props.style = style;
                self
            }
            /// Days that cannot be chosen. None unless set. A value, a
            /// closure or a signal.
            pub fn disabled_days(mut self, days: impl IntoReactive<DisabledDays>) -> Self {
                self.inner.props.disabled_days = days.into_reactive();
                self
            }
            /// The first day of the week, instead of the locale's.
            pub fn first_weekday(mut self, day: Weekday) -> Self {
                self.inner.props.first_weekday = Some(day);
                self
            }
            /// Whether choosing a day in the pop-up calendar closes it. It
            /// does unless set, except where there is a time to set too.
            pub fn closes_on_choice(mut self, closes: bool) -> Self {
                self.inner.props.closes_on_choice = Some(closes);
                self
            }
            /// Show the number of each week in the calendar: ISO 8601's.
            pub fn week_numbers(mut self, shown: bool) -> Self {
                self.inner.props.week_numbers = shown;
                self
            }
        }
    };
}

/// The methods of a picker that has a time.
macro_rules! time_methods {
    ($ty:ident) => {
        impl $ty {
            /// Show and edit the seconds. Off unless set; the value's
            /// seconds are kept either way.
            pub fn seconds(mut self, shown: bool) -> Self {
                self.inner.props.seconds = shown;
                self
            }
        }
    };
}

/// A date picker, bound to a signal.
///
/// ```
/// use aluminium_core::prelude::*;
/// # fn view() -> Result<View, DateError> {
/// let due = signal(Date::new(2026, 12, 15)?);
/// let picker = DatePicker::new(due)
///     .range(Date::new(2026, 1, 1)?..=Date::new(2026, 12, 31)?);
/// # Ok(picker.into())
/// # }
/// ```
///
/// Keep it outside the [`Dyn`](crate::Dyn) that reads its value: a rebuild
/// around the picker closes its calendar, as it drops any state built inside.
/// The same goes for [`DateTimePicker`].
///
/// ```
/// # use aluminium_core::prelude::*;
/// # fn view() -> Result<View, DateError> {
/// # let due = signal(Date::new(2026, 12, 15)?);
/// let form = Column::new()
///     .child(DatePicker::new(due))
///     .child(Dyn::new(move || Text::new(due.get().to_string()).into()));
/// # Ok(form.into())
/// # }
/// ```
pub struct DatePicker {
    inner: Builder,
}

impl DatePicker {
    /// A picker of the day in `value`.
    pub fn new(value: Signal<Date>) -> Self {
        let props = DatePickerProps::new(DateParts::Date, move || Some(day_start(value.get())));
        DatePicker {
            inner: Builder::new(props, Model::Signal(value.key()), move |at| {
                if let Some(at) = at {
                    value.set(at.date);
                }
            }),
        }
    }

    /// A picker that can be empty. While `value` is `None` it is a button
    /// titled [`empty_label`](Self::empty_label) that sets today; while it
    /// is `Some`, a picker with a button that clears it.
    pub fn optional(value: Signal<Option<Date>>) -> Self {
        let mut props = DatePickerProps::new(DateParts::Date, move || value.get().map(day_start));
        props.optional = true;
        DatePicker {
            inner: Builder::new(props, Model::Signal(value.key()), move |at| {
                value.set(at.map(|at| at.date))
            }),
        }
    }

    /// The title of the button an [optional](Self::optional) picker is
    /// while it is empty: "No date", in the user's language, unless set.
    pub fn empty_label(mut self, label: impl IntoReactive<String>) -> Self {
        self.inner.props.empty_label = Some(label.into_reactive());
        self
    }

    /// Called after the user changed the value, with the new one (`None`
    /// once an optional picker is cleared).
    pub fn on_change(mut self, f: impl Fn(Option<Date>) + 'static) -> Self {
        self.inner.on_change = Some(Rc::new(move |at| f(at.map(|at| at.date))));
        self
    }
}

common_methods!(DatePicker, Date, day_start, day_end);
date_methods!(DatePicker);

/// A time picker, bound to a signal: a field, on the user's 12 or 24-hour
/// clock.
///
/// ```
/// use aluminium_core::prelude::*;
/// # fn view() -> Result<View, DateError> {
/// let at = signal(Time::new(9, 30, 0)?);
/// # Ok(TimePicker::new(at).into())
/// # }
/// ```
pub struct TimePicker {
    inner: Builder,
}

impl TimePicker {
    /// A picker of the time in `value`.
    pub fn new(value: Signal<Time>) -> Self {
        let props = DatePickerProps::new(DateParts::Time, move || Some(time_alone(value.get())));
        TimePicker {
            inner: Builder::new(props, Model::Signal(value.key()), move |at| {
                if let Some(at) = at {
                    value.set(at.time);
                }
            }),
        }
    }

    /// Called after the user changed the value, with the new one.
    pub fn on_change(mut self, f: impl Fn(Time) + 'static) -> Self {
        self.inner.on_change = Some(Rc::new(move |at| {
            if let Some(at) = at {
                f(at.time);
            }
        }));
        self
    }
}

common_methods!(TimePicker, Time, time_alone, time_alone);
time_methods!(TimePicker);

/// A date and time picker, bound to a signal. There is no time zone: it
/// edits what a wall clock and calendar show.
///
/// ```
/// use aluminium_core::prelude::*;
/// # fn view() -> Result<View, DateError> {
/// let starts = signal("2026-12-15T09:30".parse::<DateTime>()?);
/// # Ok(DateTimePicker::new(starts).into())
/// # }
/// ```
pub struct DateTimePicker {
    inner: Builder,
}

impl DateTimePicker {
    /// A picker of the date and time in `value`.
    pub fn new(value: Signal<DateTime>) -> Self {
        let props = DatePickerProps::new(DateParts::DateAndTime, move || Some(value.get()));
        DateTimePicker {
            inner: Builder::new(props, Model::Signal(value.key()), move |at| {
                if let Some(at) = at {
                    value.set(at);
                }
            }),
        }
    }

    /// Called after the user changed the value, with the new one.
    pub fn on_change(mut self, f: impl Fn(DateTime) + 'static) -> Self {
        self.inner.on_change = Some(Rc::new(move |at| {
            if let Some(at) = at {
                f(at);
            }
        }));
        self
    }
}

common_methods!(DateTimePicker, DateTime, itself, itself);
date_methods!(DateTimePicker);
time_methods!(DateTimePicker);

//! What a date field holds while it is edited: a value per part, some of
//! them empty or half typed, and the rules that make a date of them again.
//! Pure: no views, no signals.

use super::locale::hour12;
use super::DisabledDays;
use crate::protocol::{days_in_month, Date, DateTime, Time};

/// The years a user can type, step or page to.
pub(super) const YEARS: (i32, i32) = (1, 9999);

/// One editable part of a date or time: a segment of the field.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Part {
    Year,
    Month,
    Day,
    Hour,
    Minute,
    Second,
    /// AM or PM, on a 12-hour clock.
    Period,
}

/// What the user may choose: the app's limits, resolved for a moment.
#[derive(Clone, PartialEq, Debug, Default)]
pub(super) struct Limits {
    pub min: Option<DateTime>,
    pub max: Option<DateTime>,
    pub disabled: DisabledDays,
    /// The value is a time alone: the limits are times of the value's own
    /// day.
    pub time_only: bool,
}

impl Limits {
    /// The limits of `at`.
    pub fn bounds(&self, at: DateTime) -> (Option<DateTime>, Option<DateTime>) {
        let on = |limit: Option<DateTime>| {
            limit.map(|limit| match self.time_only {
                true => DateTime::new(at.date, limit.time),
                false => limit,
            })
        };
        (on(self.min), on(self.max))
    }

    /// `at`, or the limit it is past. With limits that exclude everything
    /// (the least after the greatest), the least.
    pub fn clamp(&self, mut at: DateTime) -> DateTime {
        let (min, max) = self.bounds(at);
        if let Some(max) = max {
            at = at.min(max);
        }
        if let Some(min) = min {
            at = at.max(min);
        }
        at
    }

    /// Whether the user may choose exactly `at`.
    pub fn allows(&self, at: DateTime) -> bool {
        self.clamp(at) == at && (self.time_only || self.allows_day(at.date))
    }

    /// Whether the user may choose the day `date` (at some time of it).
    pub fn allows_day(&self, date: Date) -> bool {
        (YEARS.0..=YEARS.1).contains(&date.year)
            && self.min.is_none_or(|min| date >= min.date)
            && self.max.is_none_or(|max| date <= max.date)
            && !self.disabled.contains(date)
    }
}

/// What the user has typed into a segment so far.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Typing {
    part: Part,
    number: i32,
    digits: u8,
}

/// The parts of a value being edited. `None`: the user emptied it.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Entry {
    year: Option<i32>,
    month: Option<u8>,
    day: Option<u8>,
    /// 0 to 23. On a 12-hour clock its half of the day is `pm`'s.
    hour: Option<u8>,
    minute: Option<u8>,
    second: Option<u8>,
    pm: Option<bool>,
    typing: Option<Typing>,
    /// The last whole value: what an emptied part goes back to.
    whole: DateTime,
    /// The value the limits last let the user choose, since then.
    accepted: Option<DateTime>,
    /// The user changed it since it was last a settled value.
    edited: bool,
    /// A 12-hour clock.
    twelve: bool,
}

/// What a typed digit did.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Typed {
    /// Another digit could follow in this segment.
    Open,
    /// The segment is full: go on to the next.
    Full,
}

/// `at` as a day and a time there are. A [`Date`]'s fields are public, so
/// an app can set a month of 13.
fn real(at: DateTime) -> DateTime {
    let mut at = at;
    at.date.month = at.date.month.clamp(1, 12);
    let last = days_in_month(at.date.year, at.date.month);
    at.date.day = at.date.day.clamp(1, last);
    at.time.hour = at.time.hour.min(23);
    at.time.minute = at.time.minute.min(59);
    at.time.second = at.time.second.min(59);
    at
}

impl Entry {
    pub fn new(at: DateTime, twelve: bool) -> Self {
        let at = real(at);
        Entry {
            year: Some(at.date.year),
            month: Some(at.date.month),
            day: Some(at.date.day),
            hour: Some(at.time.hour),
            minute: Some(at.time.minute),
            second: Some(at.time.second),
            pm: Some(at.time.hour >= 12),
            typing: None,
            whole: at,
            accepted: None,
            edited: false,
            twelve,
        }
    }

    /// Whether the user changed it since [`Entry::new`] or
    /// [`Entry::settle`].
    pub fn is_edited(&self) -> bool {
        self.edited
    }

    pub fn is_twelve(&self) -> bool {
        self.twelve
    }

    /// Read and typed on a 12-hour clock, or not.
    pub fn set_twelve(&mut self, twelve: bool) {
        self.twelve = twelve;
    }

    /// The last whole value it held.
    pub fn whole(&self) -> DateTime {
        self.whole
    }

    /// The least and greatest number `part` takes. A day goes to 31
    /// whatever the month, so that a day can be typed before its month.
    fn range(&self, part: Part) -> (i32, i32) {
        match part {
            Part::Year => YEARS,
            Part::Month => (1, 12),
            Part::Day => (1, 31),
            Part::Hour if self.twelve => (1, 12),
            Part::Hour => (0, 23),
            Part::Minute | Part::Second => (0, 59),
            Part::Period => (0, 1),
        }
    }

    /// The numbers `part` steps between: as [`Entry::range`], with a day
    /// that the month has.
    pub fn step_range(&self, part: Part) -> (i32, i32) {
        match (part, self.year, self.month) {
            (Part::Day, year, Some(month)) => {
                let year = year.unwrap_or(self.whole.date.year);
                (1, i32::from(days_in_month(year, month)))
            }
            _ => self.range(part),
        }
    }

    /// The number in `part` as its segment shows it, `None` when empty.
    pub fn number(&self, part: Part) -> Option<i32> {
        let byte = |v: Option<u8>| v.map(i32::from);
        match part {
            Part::Year => self.year,
            Part::Month => byte(self.month),
            Part::Day => byte(self.day),
            Part::Hour if self.twelve => byte(self.hour.map(hour12)),
            Part::Hour => byte(self.hour),
            Part::Minute => byte(self.minute),
            Part::Second => byte(self.second),
            Part::Period => self.pm.map(i32::from),
        }
    }

    /// Set `part` from the number its segment shows.
    fn put(&mut self, part: Part, number: Option<i32>) {
        let byte = number.map(|n| n.clamp(0, 255) as u8);
        match part {
            Part::Year => self.year = number,
            Part::Month => self.month = byte,
            Part::Day => self.day = byte,
            Part::Hour if self.twelve => {
                let half = if self.pm == Some(true) { 12 } else { 0 };
                self.hour = byte.map(|h| h % 12 + half);
            }
            Part::Hour => {
                self.hour = byte;
                self.pm = byte.map(|h| h >= 12);
            }
            Part::Minute => self.minute = byte,
            Part::Second => self.second = byte,
            Part::Period => {
                self.pm = number.map(|n| n == 1);
                if let (Some(hour), Some(pm)) = (self.hour, self.pm) {
                    self.hour = Some(hour % 12 + if pm { 12 } else { 0 });
                }
            }
        }
    }

    /// The text of `part`'s segment. AM and PM are the locale's
    /// (`periods`); an empty segment shows a dash per digit.
    pub fn text(&self, part: Part, periods: &[String; 2]) -> String {
        if part == Part::Period {
            return match self.pm {
                Some(pm) => periods[usize::from(pm)].clone(),
                None => "––".into(),
            };
        }
        let typed = self.typing.filter(|t| t.part == part).map(|t| t.number);
        let width = if part == Part::Year { 4 } else { 2 };
        match typed.or_else(|| self.number(part)) {
            // The sign beside the digits, not among them.
            Some(n) if n < 0 => format!("-{:0width$}", n.unsigned_abs()),
            Some(n) => format!("{n:0width$}"),
            None => "–".repeat(width),
        }
    }

    /// Whether the user is part way through typing a number.
    pub fn is_typing(&self) -> bool {
        self.typing.is_some()
    }

    /// Type `digit` into `part`. The first digit replaces what is there;
    /// one that cannot follow the digits before it starts over.
    pub fn digit(&mut self, part: Part, digit: u32) -> Typed {
        let (min, max) = self.range(part);
        let most = if part == Part::Year { 4 } else { 2 };
        let digit = digit as i32;
        let (number, digits) = match self.typing.filter(|t| t.part == part) {
            Some(t) if t.digits < most && t.number * 10 + digit <= max => {
                (t.number * 10 + digit, t.digits + 1)
            }
            _ => (digit, 1),
        };
        self.edited = true;
        self.put(part, (number >= min).then_some(number));
        // Zeros alone are no month: they wait for a digit that makes one.
        let digits = if number == 0 && min > 0 {
            digits.min(most - 1)
        } else {
            digits
        };
        if digits == most || number * 10 > max {
            self.typing = None;
            return Typed::Full;
        }
        self.typing = Some(Typing {
            part,
            number,
            digits,
        });
        Typed::Open
    }

    /// The user is done typing: a year of one or two digits is one of the
    /// century the value was in (`26` for 2026; `0026` for the year 26).
    pub fn finish_typing(&mut self) {
        let Some(t) = self.typing.take() else {
            return;
        };
        if t.part == Part::Year && t.digits <= 2 && t.number > 0 {
            let century = self.whole.date.year.clamp(YEARS.0, YEARS.1) / 100 * 100;
            self.put(Part::Year, Some(century + t.number));
        }
    }

    /// Step `part` by `by`, wrapping within it. An empty part takes back
    /// what it held. The day stays within the month.
    pub fn step(&mut self, part: Part, by: i32) {
        self.finish_typing();
        self.edited = true;
        let Some(now) = self.number(part) else {
            self.restore(part);
            return;
        };
        let (min, max) = self.step_range(part);
        let next = match (min..=max).contains(&now) {
            // Both are within the part's range, so nothing overflows.
            true => min + (now - min + by).rem_euclid(max - min + 1),
            // From outside (a year the app set), to the nearest.
            false => now.clamp(min, max),
        };
        self.put(part, Some(next));
        self.keep_day_in_month();
    }

    /// Set `part` to `number`, within what it takes.
    pub fn set(&mut self, part: Part, number: i32) {
        self.typing = None;
        self.edited = true;
        let (min, max) = self.step_range(part);
        self.put(part, Some(number.clamp(min, max)));
        self.keep_day_in_month();
    }

    /// Set the day, keeping the time.
    pub fn set_date(&mut self, date: Date) {
        self.typing = None;
        self.edited = true;
        self.year = Some(date.year);
        self.month = Some(date.month);
        self.day = Some(date.day);
    }

    /// Set the time.
    pub fn set_time(&mut self, time: Time) {
        self.typing = None;
        self.edited = true;
        self.hour = Some(time.hour);
        self.minute = Some(time.minute);
        self.second = Some(time.second);
        self.pm = Some(time.hour >= 12);
    }

    fn keep_day_in_month(&mut self) {
        if let (Some(year), Some(month), Some(day)) = (self.year, self.month, self.day) {
            self.day = Some(day.min(days_in_month(year, month)));
        }
    }

    /// Empty `part`.
    pub fn clear(&mut self, part: Part) {
        self.typing = None;
        self.edited = true;
        self.put(part, None);
    }

    /// Give `part` back what it last held.
    fn restore(&mut self, part: Part) {
        let whole = Entry::new(self.whole, self.twelve);
        self.put(part, whole.number(part));
    }

    /// The value, if every part is there and they make a date: not while
    /// a year is being typed, which reads as another year at each digit.
    pub fn value(&self) -> Option<DateTime> {
        if self.typing.is_some_and(|t| t.part == Part::Year) {
            return None;
        }
        if self.twelve && self.pm.is_none() {
            return None;
        }
        let date = Date::new(self.year?, self.month?, self.day?).ok()?;
        let time = Time::new(self.hour?, self.minute?, self.second?).ok()?;
        Some(DateTime::new(date, time))
    }

    /// [`Entry::value`] if the user may choose it. The entry remembers it
    /// as its last whole value once it is not part of a longer number: the
    /// `1` on the way to a `19` that turns out unavailable is not what the
    /// user goes back to.
    pub fn accept(&mut self, limits: &Limits) -> Option<DateTime> {
        let value = self.value().filter(|v| limits.allows(*v))?;
        self.accepted = Some(value);
        if self.typing.is_none() {
            self.whole = value;
        }
        Some(value)
    }

    /// The editing is over (the focus left, or Return): empty parts take
    /// back what they held, a day past the month's end is its last, and
    /// the value is brought within the limits; one on a day that cannot
    /// be chosen is dropped for the last whole value. A value the limits
    /// allowed when it was entered and do not now is left as it is, for the
    /// commit to drop: the nearest one now is not what the user chose.
    /// Returns the value, or `None` when nothing had been edited.
    pub fn settle(&mut self, limits: &Limits) -> Option<DateTime> {
        if !self.edited {
            return None;
        }
        self.finish_typing();
        for part in [
            Part::Year,
            Part::Month,
            Part::Day,
            // Before the hour, whose half of the day it is.
            Part::Period,
            Part::Hour,
            Part::Minute,
            Part::Second,
        ] {
            if self.number(part).is_none() {
                self.restore(part);
            }
        }
        self.keep_day_in_month();
        let value = match self.value() {
            Some(v) if self.accepted == Some(v) => v,
            v => v
                .map(|v| limits.clamp(v))
                .filter(|v| limits.allows(*v))
                .unwrap_or(self.whole),
        };
        *self = Entry::new(value, self.twelve);
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metrics::Weekday;

    fn at(s: &str) -> DateTime {
        let s = if s.contains('T') {
            s.to_owned()
        } else {
            format!("{s}T00:00")
        };
        s.parse().unwrap()
    }

    fn entry(s: &str) -> Entry {
        Entry::new(at(s), false)
    }

    /// Type `digits` into `part`; whether the last one filled it.
    fn type_in(e: &mut Entry, part: Part, digits: &str) -> Typed {
        let mut typed = Typed::Open;
        for c in digits.chars() {
            typed = e.digit(part, c.to_digit(10).unwrap());
        }
        typed
    }

    #[test]
    fn a_segment_is_full_when_no_further_digit_could_fit() {
        for (part, digits, typed, number) in [
            (Part::Day, "1", Typed::Open, Some(1)),
            (Part::Day, "3", Typed::Open, Some(3)),
            (Part::Day, "4", Typed::Full, Some(4)),
            (Part::Day, "15", Typed::Full, Some(15)),
            (Part::Day, "31", Typed::Full, Some(31)),
            // 32 is no day: the 2 starts over.
            (Part::Day, "32", Typed::Open, Some(2)),
            (Part::Day, "0", Typed::Open, None),
            (Part::Day, "05", Typed::Full, Some(5)),
            (Part::Day, "00", Typed::Open, None),
            (Part::Day, "007", Typed::Full, Some(7)),
            (Part::Month, "1", Typed::Open, Some(1)),
            (Part::Month, "2", Typed::Full, Some(2)),
            (Part::Month, "12", Typed::Full, Some(12)),
            (Part::Month, "15", Typed::Full, Some(5)),
            (Part::Hour, "2", Typed::Open, Some(2)),
            (Part::Hour, "3", Typed::Full, Some(3)),
            (Part::Hour, "00", Typed::Full, Some(0)),
            (Part::Minute, "5", Typed::Open, Some(5)),
            (Part::Minute, "6", Typed::Full, Some(6)),
            (Part::Year, "202", Typed::Open, Some(202)),
            (Part::Year, "2027", Typed::Full, Some(2027)),
            (Part::Year, "0026", Typed::Full, Some(26)),
        ] {
            let mut e = entry("2026-01-20T09:30");
            assert_eq!(type_in(&mut e, part, digits), typed, "{part:?} {digits}");
            assert_eq!(e.number(part), number, "{part:?} {digits}");
        }
    }

    #[test]
    fn twelve_hour_typing_keeps_the_half_of_the_day() {
        let mut e = Entry::new(at("2026-01-20T21:30"), true);
        assert_eq!(e.number(Part::Hour), Some(9));
        assert_eq!(type_in(&mut e, Part::Hour, "1"), Typed::Open);
        assert_eq!(e.value(), Some(at("2026-01-20T13:30")));
        assert_eq!(type_in(&mut e, Part::Hour, "2"), Typed::Full);
        assert_eq!(e.value(), Some(at("2026-01-20T12:30")));
        e.step(Part::Period, 1);
        assert_eq!(e.value(), Some(at("2026-01-20T00:30")));
        assert_eq!(e.number(Part::Hour), Some(12), "midnight is 12 AM");
        e.step(Part::Hour, 1);
        assert_eq!(e.value(), Some(at("2026-01-20T01:30")));
        e.step(Part::Hour, -2);
        assert_eq!(e.value(), Some(at("2026-01-20T11:30")), "wraps in the half");
    }

    #[test]
    fn steps_wrap_within_the_part() {
        for (from, part, by, to) in [
            ("2026-01-31", Part::Day, 1, "2026-01-01"),
            ("2026-02-28", Part::Day, 1, "2026-02-01"),
            ("2024-02-28", Part::Day, 1, "2024-02-29"),
            ("2026-04-01", Part::Day, -1, "2026-04-30"),
            ("2026-12-15", Part::Month, 1, "2026-01-15"),
            ("2026-01-15", Part::Month, -1, "2026-12-15"),
            ("2026-01-31", Part::Month, 1, "2026-02-28"),
            ("2024-02-29", Part::Year, 1, "2025-02-28"),
            ("9999-01-01", Part::Year, 1, "0001-01-01"),
            ("0001-01-01", Part::Year, -1, "9999-01-01"),
            ("2026-01-15T23:59", Part::Hour, 1, "2026-01-15T00:59"),
            ("2026-01-15T23:59", Part::Minute, 1, "2026-01-15T23:00"),
        ] {
            let mut e = entry(from);
            e.step(part, by);
            assert_eq!(e.value(), Some(at(to)), "{from} {part:?} {by}");
        }
        // A year the app set out of reach steps to the nearest in reach.
        let mut e = Entry::new(
            DateTime::new(Date::new(-44, 3, 15).unwrap(), Time::default()),
            false,
        );
        assert_eq!(e.text(Part::Year, &Default::default()), "-0044");
        e.step(Part::Year, 1);
        assert_eq!(e.number(Part::Year), Some(1));
    }

    #[test]
    fn any_date_the_type_holds_can_be_stepped() {
        for year in [i32::MIN, i32::MIN + 1, 0, 10_000, i32::MAX - 1, i32::MAX] {
            for by in [1, -1] {
                for part in [Part::Year, Part::Month, Part::Day] {
                    let mut e = Entry::new(
                        DateTime::new(Date::new(year, 1, 1).unwrap(), Time::default()),
                        false,
                    );
                    e.step(part, by);
                    if part == Part::Year {
                        let nearest = year.clamp(YEARS.0, YEARS.1);
                        assert_eq!(e.number(part), Some(nearest), "{year} {by}");
                    }
                    assert!(e.settle(&Limits::default()).is_some());
                }
            }
        }
        // A date's fields are public.
        let mut never = at("2026-02-10");
        never.date.month = 13;
        never.date.day = 0;
        for part in [Part::Year, Part::Month, Part::Day] {
            Entry::new(never, false).step(part, 1);
        }
    }

    #[test]
    fn a_value_the_limits_no_longer_allow_is_not_changed_for_another() {
        let until = |s: &str| Limits {
            max: Some(at(s)),
            ..Limits::default()
        };
        let mut e = entry("2026-12-15");
        type_in(&mut e, Part::Day, "18");
        assert_eq!(e.accept(&Limits::default()), Some(at("2026-12-18")));
        assert_eq!(e.settle(&until("2026-12-16")), Some(at("2026-12-18")));
        // One that was never allowed is brought to the nearest, as ever.
        let mut e = entry("2026-12-15");
        type_in(&mut e, Part::Day, "18");
        assert_eq!(e.accept(&until("2026-12-16")), None);
        assert_eq!(e.settle(&until("2026-12-16")), Some(at("2026-12-16")));
    }

    #[test]
    fn a_day_can_be_typed_before_its_month() {
        let mut e = entry("2026-02-10");
        assert_eq!(type_in(&mut e, Part::Day, "31"), Typed::Full);
        assert_eq!(e.value(), None, "31 February is no date yet");
        type_in(&mut e, Part::Month, "12");
        assert_eq!(e.value(), Some(at("2026-12-31")));
        // Left at that, it is the month's last day.
        let mut e = entry("2026-02-10");
        type_in(&mut e, Part::Day, "31");
        assert_eq!(e.settle(&Limits::default()), Some(at("2026-02-28")));
    }

    #[test]
    fn a_year_counts_once_it_is_typed() {
        let mut e = entry("2024-02-29");
        for digit in [2, 0, 2] {
            e.digit(Part::Year, digit);
            assert_eq!(e.value(), None);
        }
        e.digit(Part::Year, 8);
        assert_eq!(e.value(), Some(at("2028-02-29")), "the 29th survives");
        for (typed, year) in [("27", 2027), ("7", 2007), ("0", 2026), ("327", 327)] {
            let mut e = entry("2026-03-01");
            type_in(&mut e, Part::Year, typed);
            let settled = e.settle(&Limits::default()).unwrap();
            assert_eq!(settled.date.year, year, "{typed}");
        }
    }

    #[test]
    fn an_emptied_part_takes_back_its_value() {
        let mut e = entry("2026-12-15");
        e.clear(Part::Month);
        assert_eq!(e.value(), None);
        assert_eq!(e.text(Part::Month, &Default::default()), "––");
        assert_eq!(e.settle(&Limits::default()), Some(at("2026-12-15")));
        assert!(!e.is_edited());
        assert_eq!(e.settle(&Limits::default()), None, "nothing to settle");
        // The other parts keep what was typed.
        e.clear(Part::Month);
        type_in(&mut e, Part::Day, "03");
        assert_eq!(e.settle(&Limits::default()), Some(at("2026-12-03")));
        // Stepping one gives it back, too.
        e.clear(Part::Year);
        e.step(Part::Year, 1);
        assert_eq!(e.value(), Some(at("2026-12-03")));
        // Emptied halves of the day.
        let mut e = Entry::new(at("2026-12-15T21:00"), true);
        e.clear(Part::Period);
        assert_eq!(e.value(), None);
        assert_eq!(e.settle(&Limits::default()), Some(at("2026-12-15T21:00")));
        e.clear(Part::Hour);
        assert_eq!(e.settle(&Limits::default()), Some(at("2026-12-15T21:00")));
    }

    #[test]
    fn a_settled_value_is_within_the_limits() {
        let limits = Limits {
            min: Some(at("2026-03-10")),
            max: Some(at("2026-03-20T23:59:59")),
            disabled: DisabledDays::Weekdays(vec![Weekday::Sunday]),
            time_only: false,
        };
        let mut e = entry("2026-03-14");
        type_in(&mut e, Part::Day, "25");
        assert_eq!(e.accept(&limits), None, "past the greatest");
        assert_eq!(e.settle(&limits), Some(at("2026-03-20T23:59:59")));
        let mut e = entry("2026-03-14");
        type_in(&mut e, Part::Day, "02");
        assert_eq!(e.settle(&limits), Some(at("2026-03-10")));
        // The 15th is a Sunday.
        let mut e = entry("2026-03-14");
        type_in(&mut e, Part::Day, "15");
        assert_eq!(e.accept(&limits), None);
        assert_eq!(e.settle(&limits), Some(at("2026-03-14")), "the old value");
        // What the app set is left alone.
        let mut e = entry("2020-01-01");
        assert_eq!(e.settle(&limits), None);
        assert_eq!(e.value(), Some(at("2020-01-01")));
    }

    #[test]
    fn time_limits_are_of_the_day_the_value_is_on() {
        let limits = Limits {
            min: Some(at("1970-01-01T09:00")),
            max: Some(at("1970-01-01T17:00")),
            time_only: true,
            ..Limits::default()
        };
        assert!(limits.allows(at("2026-01-15T12:00")));
        assert_eq!(limits.clamp(at("2026-01-15T18:30")), at("2026-01-15T17:00"));
        assert_eq!(limits.clamp(at("2026-01-15T01:00")), at("2026-01-15T09:00"));
    }

    #[test]
    fn limits_the_wrong_way_round_do_not_panic() {
        let limits = Limits {
            min: Some(at("2026-03-20")),
            max: Some(at("2026-03-10")),
            ..Limits::default()
        };
        assert_eq!(limits.clamp(at("2026-03-15")), at("2026-03-20"));
        assert!(!limits.allows_day(at("2026-03-15").date));
        let mut e = entry("2026-03-15");
        e.step(Part::Day, 1);
        assert_eq!(e.settle(&limits), Some(at("2026-03-15")));
    }
}

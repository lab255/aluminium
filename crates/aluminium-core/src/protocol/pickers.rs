//! The pickers' vocabulary (`WAVE6.md` §2.2 and §2.3, protocol version
//! 16): plain dates and times, the colour well, gradients on shapes, and
//! an adjustable accessibility range for drawn controls.

use super::Rgba;

/// A day in the proleptic Gregorian calendar, with no time zone. Orders
/// by year, then month, then day.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct Date {
    pub year: i32,
    /// 1 to 12.
    pub month: u8,
    /// 1 to the month's length.
    pub day: u8,
}

impl Date {
    /// The day, if it exists: a month from 1 to 12 and a day from 1 to the
    /// month's length.
    pub const fn new(year: i32, month: u8, day: u8) -> Result<Self, DateError> {
        if month == 0 || month > 12 {
            return Err(DateError::Month(month));
        }
        if day == 0 || day > days_in_month(year, month) {
            return Err(DateError::Day { year, month, day });
        }
        Ok(Self { year, month, day })
    }

    /// The day `days` after this one (before it when negative), or `None`
    /// when its year does not fit in an `i32`.
    pub fn add_days(self, days: i64) -> Option<Self> {
        Self::from_day_number(self.day_number().checked_add(days)?)
    }

    /// The same day `months` later (earlier when negative), or the
    /// month's last day where it has no such day: a month after 31 January
    /// is 28 or 29 February. `None` when the year does not fit in an
    /// `i32`.
    pub fn add_months(self, months: i32) -> Option<Self> {
        let month = i64::from(self.year) * 12 + i64::from(self.month) - 1 + i64::from(months);
        let year = i32::try_from(month.div_euclid(12)).ok()?;
        let month = month.rem_euclid(12) as u8 + 1;
        let day = self.day.min(days_in_month(year, month));
        Some(Self { year, month, day })
    }

    /// The day of the week.
    pub fn weekday(self) -> crate::metrics::Weekday {
        // Day 0, 1970-01-01, was a Thursday.
        let from_monday = (self.day_number() + 3).rem_euclid(7);
        crate::metrics::Weekday::ALL[from_monday as usize]
    }

    /// The ISO 8601 week the day is in, 1 to 53: weeks start on Monday,
    /// and a year's week 1 holds its first Thursday.
    pub fn iso_week(self) -> u8 {
        let to_thursday = 3 - self.weekday() as i64;
        // A week's number is its Thursday's: how many Thursdays its year
        // has had.
        // Its year may be one past the last a `Date` has.
        let thursday = self.day_number() + to_thursday;
        let (year, _, _) = civil(thursday);
        ((thursday - day_number(year, 1, 1)) / 7 + 1) as u8
    }

    /// Days since 1970-01-01.
    fn day_number(self) -> i64 {
        day_number(self.year.into(), self.month, self.day)
    }

    /// The day `days` after 1970-01-01; `None` when its year does not fit.
    fn from_day_number(days: i64) -> Option<Self> {
        // Far past any `Date`, and before the arithmetic could overflow.
        if days.unsigned_abs() > 1 << 40 {
            return None;
        }
        let (year, month, day) = civil(days);
        let year = i32::try_from(year).ok()?;
        Some(Date { year, month, day })
    }
}

/// Days from 1970-01-01 to a day (Howard Hinnant's days-from-civil). For
/// any `i32` year and those beside them.
fn day_number(year: i64, month: u8, day: u8) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let month = i64::from(month);
    let from_march = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * from_march + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The year, month and day `days` after 1970-01-01 (Howard Hinnant's
/// days-to-civil, over 400-year eras).
fn civil(days: i64) -> (i64, u8, u8) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u8;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

/// ISO 8601: `2026-01-15`. A year before 0 or after 9999 has a sign, as
/// the standard asks: `-0044-03-15`, `+12026-01-15`.
impl std::fmt::Display for Date {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let sign = match self.year {
            ..=-1 => "-",
            0..=9999 => "",
            _ => "+",
        };
        let year = self.year.unsigned_abs();
        write!(f, "{sign}{year:04}-{:02}-{:02}", self.month, self.day)
    }
}

/// Reads what [`Display`](std::fmt::Display) prints.
impl std::str::FromStr for Date {
    type Err = DateError;

    fn from_str(s: &str) -> Result<Self, DateError> {
        let (sign, rest) = match s.as_bytes().first() {
            Some(b'-') => (-1, &s[1..]),
            Some(b'+') => (1, &s[1..]),
            _ => (1, s),
        };
        let mut parts = rest.split('-');
        let (Some(year), Some(month), Some(day), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(DateError::Format);
        };
        // More than four digits need a sign.
        let signed = rest.len() != s.len();
        if year.len() < 4 || (year.len() > 4 && !signed) {
            return Err(DateError::Format);
        }
        let year = sign * digits(year)?;
        let year = i32::try_from(year).map_err(|_| DateError::Format)?;
        Date::new(year, two_digits(month)?, two_digits(day)?)
    }
}

/// `s` as a number, if it is nothing but one to ten digits.
fn digits(s: &str) -> Result<i64, DateError> {
    let plain = !s.is_empty() && s.len() <= 10 && s.bytes().all(|b| b.is_ascii_digit());
    if !plain {
        return Err(DateError::Format);
    }
    s.parse().map_err(|_| DateError::Format)
}

fn two_digits(s: &str) -> Result<u8, DateError> {
    if s.len() != 2 {
        return Err(DateError::Format);
    }
    digits(s).map(|n| n as u8)
}

/// Why [`Date::new`] or [`Time::new`] refused its parts, or a date or time
/// could not be read from text.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum DateError {
    /// Not a month from 1 to 12.
    Month(u8),
    /// Not a day of that month.
    Day { year: i32, month: u8, day: u8 },
    /// Not an hour from 0 to 23.
    Hour(u8),
    /// Not a minute from 0 to 59.
    Minute(u8),
    /// Not a second from 0 to 59.
    Second(u8),
    /// Not text in the ISO 8601 form these types print.
    Format,
}

impl std::fmt::Display for DateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DateError::Month(m) => write!(f, "month {m} is not 1 to 12"),
            DateError::Day { year, month, day } => {
                write!(f, "{year:04}-{month:02} has no day {day}")
            }
            DateError::Hour(h) => write!(f, "hour {h} is not 0 to 23"),
            DateError::Minute(m) => write!(f, "minute {m} is not 0 to 59"),
            DateError::Second(s) => write!(f, "second {s} is not 0 to 59"),
            DateError::Format => write!(f, "not an ISO 8601 date or time"),
        }
    }
}

impl std::error::Error for DateError {}

/// Whether `year` is a leap year in the proleptic Gregorian calendar.
pub const fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// The number of days in `month` (1 to 12) of `year`; 0 for another month.
pub const fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// A time of day on a 24-hour clock, with no time zone.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct Time {
    /// 0 to 23.
    pub hour: u8,
    /// 0 to 59.
    pub minute: u8,
    /// 0 to 59: no leap seconds.
    pub second: u8,
}

impl Time {
    /// The time of day, if it is one.
    pub const fn new(hour: u8, minute: u8, second: u8) -> Result<Self, DateError> {
        if hour > 23 {
            return Err(DateError::Hour(hour));
        }
        if minute > 59 {
            return Err(DateError::Minute(minute));
        }
        if second > 59 {
            return Err(DateError::Second(second));
        }
        Ok(Self {
            hour,
            minute,
            second,
        })
    }
}

/// ISO 8601: `09:30:00`.
impl std::fmt::Display for Time {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:02}:{:02}:{:02}", self.hour, self.minute, self.second)
    }
}

/// Reads `09:30:00` or `09:30`.
impl std::str::FromStr for Time {
    type Err = DateError;

    fn from_str(s: &str) -> Result<Self, DateError> {
        let parts: Vec<&str> = s.split(':').collect();
        match parts[..] {
            [h, m] => Time::new(two_digits(h)?, two_digits(m)?, 0),
            [h, m, s] => Time::new(two_digits(h)?, two_digits(m)?, two_digits(s)?),
            _ => Err(DateError::Format),
        }
    }
}

/// A wall-clock date and time, with no time zone.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct DateTime {
    pub date: Date,
    pub time: Time,
}

impl DateTime {
    pub const fn new(date: Date, time: Time) -> Self {
        Self { date, time }
    }

    /// 1970-01-01 00:00:00.
    pub const UNIX_EPOCH: DateTime = DateTime {
        date: Date {
            year: 1970,
            month: 1,
            day: 1,
        },
        time: Time {
            hour: 0,
            minute: 0,
            second: 0,
        },
    };

    /// The civil date and time `seconds` after 1970-01-01 00:00:00, with no
    /// time zone (a Unix time gives UTC).
    ///
    /// Defined for every `i64`: the arithmetic cannot overflow (a day count
    /// is under 2^47). `None` only when the year does not fit in a
    /// [`Date`]'s `i32` (years -2,147,483,648 to 2,147,483,647), which is
    /// beyond about ±6.8 × 10^16 seconds.
    pub fn from_unix_seconds(seconds: i64) -> Option<Self> {
        let days = seconds.div_euclid(86_400);
        let rest = seconds.rem_euclid(86_400);
        let date = Date::from_day_number(days)?;
        Some(Self {
            date,
            time: Time {
                hour: (rest / 3_600) as u8,
                minute: (rest % 3_600 / 60) as u8,
                second: (rest % 60) as u8,
            },
        })
    }
}

/// ISO 8601: `2026-01-15T09:30:00`.
impl std::fmt::Display for DateTime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}T{}", self.date, self.time)
    }
}

/// Reads `2026-01-15T09:30:00` or `2026-01-15T09:30`. A time zone is
/// refused: these types have none.
impl std::str::FromStr for DateTime {
    type Err = DateError;

    fn from_str(s: &str) -> Result<Self, DateError> {
        let (date, time) = s.split_once('T').ok_or(DateError::Format)?;
        Ok(DateTime::new(date.parse()?, time.parse()?))
    }
}

/// Which parts of a [`DateTime`] a date picker shows and edits.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum DateParts {
    #[default]
    Date,
    /// Hours and minutes.
    Time,
    TimeWithSeconds,
    DateAndTime,
}

/// How a date picker looks.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum DateStyle {
    /// A field with a segment per part and a pop-up calendar.
    #[default]
    Field,
    /// A month calendar in the page.
    Calendar,
}

/// When a colour well reports a colour the user is choosing.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub enum ColorUpdate {
    /// While the user drags, and again, committed, when they let go.
    #[default]
    Live,
    /// Only when the user commits a colour.
    OnCommit,
}

/// One colour stop of a [`LinearGradient`].
#[derive(Clone, Copy, PartialEq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct GradientStop {
    /// 0 to 1, along the gradient's line.
    pub offset: f32,
    pub color: Rgba,
}

impl GradientStop {
    pub const fn new(offset: f32, color: Rgba) -> Self {
        Self { offset, color }
    }
}

/// A linear gradient that fills a `Shape` in place of its `Fill`
/// ([`Prop::Gradient`](super::Prop::Gradient)). The points are fractions of
/// the shape's frame, from 0 to 1. Stops are 2 to 16, in ascending order,
/// interpolated in sRGB without premultiplied alpha; the first and last colours
/// run on before and after them. A band of one colour lies at right angles to
/// the line as drawn, in points, not in fractions. With both points the same,
/// the last stop's colour fills the shape. Gradients do not animate.
#[derive(Clone, PartialEq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct LinearGradient {
    pub from: (f32, f32),
    pub to: (f32, f32),
    pub stops: Vec<GradientStop>,
}

impl LinearGradient {
    /// The fewest stops a gradient has.
    pub const MIN_STOPS: usize = 2;
    /// The most stops a gradient has.
    pub const MAX_STOPS: usize = 16;

    pub fn new(from: (f32, f32), to: (f32, f32), stops: Vec<GradientStop>) -> Self {
        Self { from, to, stops }
    }

    /// Whether a backend can draw it as the contract says: both points
    /// within the frame (each coordinate from 0 to 1), and 2 to 16 stops
    /// with offsets ascending from 0 to 1.
    pub fn is_valid(&self) -> bool {
        let finite = [self.from.0, self.from.1, self.to.0, self.to.1]
            .iter()
            .all(|v| (0.0..=1.0).contains(v));
        let count = (Self::MIN_STOPS..=Self::MAX_STOPS).contains(&self.stops.len());
        let ordered = self.stops.iter().all(|s| (0.0..=1.0).contains(&s.offset))
            && self.stops.windows(2).all(|w| w[0].offset <= w[1].offset);
        finite && count && ordered
    }

    /// The one colour that fills the whole shape when the two points are
    /// the same, so that there is no line to run along: the last stop's.
    pub fn solid(&self) -> Option<Rgba> {
        (self.from == self.to)
            .then(|| self.stops.last())
            .flatten()
            .map(|stop| stop.color)
    }

    /// The colour at `offset` along the line (0 to 1): sRGB components and
    /// alpha each interpolated on their own, and the first and last stops'
    /// colours before and after them. `None` without stops.
    pub fn color_at(&self, offset: f32) -> Option<Rgba> {
        let (first, last) = (self.stops.first()?, self.stops.last()?);
        // The last of several stops at one offset wins, as from there on.
        let Some(after) = self.stops.iter().position(|s| s.offset > offset) else {
            return Some(last.color);
        };
        if after == 0 {
            return Some(first.color);
        }
        let (a, b) = (self.stops[after - 1], self.stops[after]);
        let t = (offset - a.offset) / (b.offset - a.offset);
        let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round() as u8;
        Some(Rgba::new(
            mix(a.color.r, b.color.r),
            mix(a.color.g, b.color.g),
            mix(a.color.b, b.color.b),
            mix(a.color.a, b.color.a),
        ))
    }

    /// The colour a backend without `Capabilities::shape_gradients` fills
    /// the shape with: the one half way along.
    pub fn middle(&self) -> Option<Rgba> {
        self.solid().or_else(|| self.color_at(0.5))
    }
}

/// A value assistive technology can read and adjust on a `Surface` with a
/// `Slider` or `SpinButton` role ([`Prop::AccessibilityRange`](super::Prop::AccessibilityRange)):
/// a drawn colour square, a colour panel's sliders, a date segment; and, where the
/// backend has no split views, with the `Separator` role: a divider the core makes.
/// Stepping adds or subtracts `step`; the core clamps.
#[derive(Clone, PartialEq, Debug)]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct AccessibilityRange {
    pub value: f64,
    pub min: f64,
    pub max: f64,
    pub step: f64,
    /// The value as read out ("March", "50 percent"); empty: the number.
    pub text: String,
}

impl AccessibilityRange {
    pub fn new(value: f64, min: f64, max: f64, step: f64) -> Self {
        Self {
            value,
            min,
            max,
            step,
            text: String::new(),
        }
    }

    /// Read out as `text`.
    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.text = text.into();
        self
    }

    /// `value` within the range: what the core hands on for a value an
    /// assistive client asks for. `None` for one that is no number.
    pub fn clamp(&self, value: f64) -> Option<f64> {
        // Not `f64::clamp`, which panics on a range that is empty.
        (!value.is_nan()).then(|| value.min(self.max).max(self.min))
    }

    /// The value one step up or down, within the range.
    pub fn stepped(&self, up: bool) -> Option<f64> {
        self.clamp(self.value + if up { self.step } else { -self.step })
    }

    /// The value in words, unless they only repeat the number: what a
    /// platform reads out in the number's place.
    pub fn words(&self) -> Option<&str> {
        (!self.text.is_empty() && self.text != self.value.to_string()).then_some(&self.text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_exist_only_on_their_calendar() {
        assert!(Date::new(2024, 2, 29).is_ok());
        assert!(Date::new(2023, 2, 29).is_err());
        assert!(
            Date::new(1900, 2, 29).is_err(),
            "a century is not a leap year"
        );
        assert!(Date::new(2000, 2, 29).is_ok(), "unless it divides by 400");
        assert!(Date::new(2026, 13, 1).is_err());
        assert!(Date::new(2026, 4, 31).is_err());
        assert!(
            Date::new(-44, 3, 15).is_ok(),
            "proleptic: before year 1 too"
        );
        assert!(Time::new(23, 59, 59).is_ok());
        assert!(Time::new(24, 0, 0).is_err());
        assert_eq!(Date::new(2026, 13, 1), Err(DateError::Month(13)));
        assert_eq!(
            Date::new(2023, 2, 29),
            Err(DateError::Day {
                year: 2023,
                month: 2,
                day: 29
            })
        );
        assert_eq!(Time::new(9, 60, 0), Err(DateError::Minute(60)));
        assert_eq!(Time::new(9, 0, 60), Err(DateError::Second(60)));
        assert_eq!(
            DateError::Day {
                year: 2023,
                month: 2,
                day: 29
            }
            .to_string(),
            "2023-02 has no day 29"
        );
    }

    #[test]
    fn date_times_order_by_calendar_then_clock() {
        let at =
            |y, mo, d, h| DateTime::new(Date::new(y, mo, d).unwrap(), Time::new(h, 0, 0).unwrap());
        assert!(at(2026, 1, 15, 23) < at(2026, 1, 16, 0));
        assert!(at(2025, 12, 31, 12) < at(2026, 1, 1, 0));
        assert!(at(2026, 2, 1, 0) > at(2026, 1, 31, 23));
    }

    #[test]
    fn unix_seconds_become_civil_dates() {
        let at = |s| DateTime::from_unix_seconds(s).expect("in range");
        let ymd_hms = |d: DateTime| {
            (
                d.date.year,
                d.date.month,
                d.date.day,
                d.time.hour,
                d.time.minute,
                d.time.second,
            )
        };
        assert_eq!(ymd_hms(at(0)), (1970, 1, 1, 0, 0, 0));
        assert_eq!(ymd_hms(at(-1)), (1969, 12, 31, 23, 59, 59));
        assert_eq!(ymd_hms(at(951_782_400)), (2000, 2, 29, 0, 0, 0));
        // 2026-01-15 09:30:00 UTC.
        assert_eq!(ymd_hms(at(1_768_469_400)), (2026, 1, 15, 9, 30, 0));
    }

    fn date(s: &str) -> Date {
        s.parse().unwrap_or_else(|e| panic!("{s}: {e}"))
    }

    /// Known days of the week, 1600 to 2400: leap years, centuries that
    /// are and are not, and the days either side of a leap day.
    #[test]
    fn weekdays_match_known_dates() {
        use crate::metrics::Weekday as W;
        for (day, weekday) in [
            ("1600-01-01", W::Saturday),
            ("1600-02-29", W::Tuesday),
            ("1600-03-01", W::Wednesday),
            ("1700-03-01", W::Monday),
            ("1776-07-04", W::Thursday),
            ("1800-02-28", W::Friday),
            ("1800-03-01", W::Saturday),
            ("1865-04-14", W::Friday),
            ("1900-01-01", W::Monday),
            ("1900-02-28", W::Wednesday),
            ("1900-03-01", W::Thursday),
            ("1969-07-20", W::Sunday),
            ("1970-01-01", W::Thursday),
            ("1999-12-31", W::Friday),
            ("2000-01-01", W::Saturday),
            ("2000-02-29", W::Tuesday),
            ("2024-02-29", W::Thursday),
            ("2026-01-15", W::Thursday),
            ("2026-12-21", W::Monday),
            ("2100-02-28", W::Sunday),
            ("2100-03-01", W::Monday),
            ("2400-02-29", W::Tuesday),
            ("2400-12-31", W::Sunday),
        ] {
            assert_eq!(date(day).weekday(), weekday, "{day}");
        }
    }

    /// Every day from 1600 to 2400, walked one at a time against the
    /// calendar's own rule: the number of days in each month.
    #[test]
    fn add_days_walks_the_calendar_from_1600_to_2400() {
        let first = date("1600-01-01");
        let mut day = first;
        let mut weekday = 5; // a Saturday, from Monday
        let mut count = 0i64;
        while day.year <= 2400 {
            assert_eq!(day.weekday() as usize, weekday, "{day}");
            assert_eq!(first.add_days(count), Some(day));
            assert_eq!(day.add_days(-count), Some(first));
            let next = if day.day < days_in_month(day.year, day.month) {
                Date::new(day.year, day.month, day.day + 1)
            } else if day.month < 12 {
                Date::new(day.year, day.month + 1, 1)
            } else {
                Date::new(day.year + 1, 1, 1)
            };
            day = next.unwrap();
            weekday = (weekday + 1) % 7;
            count += 1;
        }
        assert_eq!(count, 146_097 * 2 + 366, "801 years, 2400 a leap year");
    }

    #[test]
    fn add_months_clamps_to_the_months_length() {
        for (from, months, to) in [
            ("2026-01-31", 1, "2026-02-28"),
            ("2024-01-31", 1, "2024-02-29"),
            ("1900-01-31", 1, "1900-02-28"),
            ("2000-01-31", 1, "2000-02-29"),
            ("2024-02-29", 12, "2025-02-28"),
            ("2024-02-29", 48, "2028-02-29"),
            ("2026-03-31", -1, "2026-02-28"),
            ("2026-12-15", 1, "2027-01-15"),
            ("2026-01-15", -1, "2025-12-15"),
            ("2026-05-31", 0, "2026-05-31"),
            ("0001-01-31", -11, "0000-02-29"),
        ] {
            assert_eq!(date(from).add_months(months), Some(date(to)), "{from}");
        }
    }

    #[test]
    fn arithmetic_past_an_i32_year_is_none() {
        let last = Date::new(i32::MAX, 12, 31).unwrap();
        assert_eq!(last.add_days(1), None);
        assert_eq!(last.add_months(1), None);
        assert_eq!(last.add_days(i64::MAX), None);
        let first = Date::new(i32::MIN, 1, 1).unwrap();
        assert_eq!(first.add_days(-1), None);
        assert_eq!(first.add_days(i64::MIN), None);
        assert_eq!(first.add_months(-1), None);
        assert_eq!(first.add_months(i32::MIN), None);
        assert_eq!(last.add_days(0), Some(last));
    }

    /// The calendar repeats every 400 years, so a year at either end of the
    /// type has the weeks of one in the middle.
    #[test]
    fn iso_weeks_are_right_in_the_first_and_last_years() {
        for year in [i32::MIN, i32::MIN + 1, i32::MAX - 1, i32::MAX] {
            let same = 2000 + year.rem_euclid(400);
            for month in 1..=12 {
                for day in 1..=days_in_month(year, month) {
                    let far = Date { year, month, day };
                    let near = Date { year: same, ..far };
                    assert_eq!(far.weekday(), near.weekday(), "{far}");
                    assert_eq!(far.iso_week(), near.iso_week(), "{far}");
                }
            }
        }
        assert_eq!(date("+2147483647-12-31").add_days(1), None);
        assert_eq!(date("-2147483648-01-01").add_days(-1), None);
        assert_eq!(date("2026-01-01").add_days(i64::MAX), None);
        assert_eq!(date("2026-01-01").add_days(i64::MIN), None);
    }

    #[test]
    fn iso_weeks_match_known_dates() {
        for (day, week) in [
            ("2020-12-31", 53),
            ("2021-01-03", 53),
            ("2021-01-04", 1),
            ("2024-12-30", 1),
            ("2026-01-01", 1),
            ("2026-12-21", 52),
            ("2026-12-31", 53),
            ("2027-01-01", 53),
            ("2027-01-04", 1),
        ] {
            assert_eq!(date(day).iso_week(), week, "{day}");
        }
    }

    #[test]
    fn dates_and_times_print_and_read_iso_8601() {
        for text in [
            "2026-01-15",
            "0001-01-01",
            "9999-12-31",
            "0000-02-29",
            "-0044-03-15",
            "+12026-01-15",
        ] {
            assert_eq!(date(text).to_string(), text);
        }
        let time: Time = "09:30:05".parse().unwrap();
        assert_eq!((time.hour, time.minute, time.second), (9, 30, 5));
        assert_eq!(time.to_string(), "09:30:05");
        assert_eq!("09:30".parse::<Time>().unwrap().to_string(), "09:30:00");
        let at: DateTime = "2026-01-15T09:30".parse().unwrap();
        assert_eq!(at.to_string(), "2026-01-15T09:30:00");

        for bad in [
            "",
            "2026",
            "2026-1-5",
            "26-01-15",
            "12026-01-15",
            "2026-01-15T09:30",
            "2026-01-15 ",
            "2026-0a-15",
            "+99999999999-01-01",
            "2026-01-+1",
            "\u{0662}\u{0660}26-01-15",
        ] {
            assert_eq!(bad.parse::<Date>(), Err(DateError::Format), "{bad:?}");
        }
        assert_eq!("2026-13-01".parse::<Date>(), Err(DateError::Month(13)));
        assert_eq!("24:00".parse::<Time>(), Err(DateError::Hour(24)));
        assert_eq!("9:30".parse::<Time>(), Err(DateError::Format));
        assert_eq!(
            "2026-01-15T09:30:00Z".parse::<DateTime>(),
            Err(DateError::Format),
            "no time zones"
        );
        assert_eq!("2026-01-15".parse::<DateTime>(), Err(DateError::Format));
    }

    #[test]
    fn unix_seconds_beyond_an_i32_year_are_refused_not_narrowed() {
        assert_eq!(DateTime::from_unix_seconds(i64::MAX), None);
        assert_eq!(DateTime::from_unix_seconds(i64::MIN), None);
        // The last second of year i32::MAX is in range.
        let last = DateTime::from_unix_seconds(67_767_976_233_532_799).expect("in range");
        assert_eq!(
            (last.date.year, last.date.month, last.date.day),
            (i32::MAX, 12, 31)
        );
        assert_eq!(DateTime::from_unix_seconds(67_767_976_233_532_800), None);
        assert_eq!(DateTime::from_unix_seconds(0), Some(DateTime::UNIX_EPOCH));
    }

    #[test]
    fn a_gradient_has_two_to_sixteen_ascending_stops() {
        let stop = |o| GradientStop::new(o, Rgba::rgb(0, 0, 0));
        let g = |stops| LinearGradient::new((0.0, 0.0), (1.0, 0.0), stops);
        assert!(g(vec![stop(0.0), stop(1.0)]).is_valid());
        assert!(!g(vec![stop(0.0)]).is_valid());
        assert!(!g((0..17).map(|i| stop(i as f32 / 16.0)).collect()).is_valid());
        assert!(!g(vec![stop(0.6), stop(0.4)]).is_valid());
        assert!(!g(vec![stop(0.0), stop(1.5)]).is_valid());
    }

    #[test]
    fn a_gradients_colours_run_between_its_stops() {
        let g = LinearGradient::new(
            (0.0, 0.0),
            (1.0, 0.0),
            vec![
                GradientStop::new(0.25, Rgba::new(255, 0, 0, 0)),
                GradientStop::new(0.75, Rgba::new(0, 0, 255, 200)),
                GradientStop::new(0.75, Rgba::rgb(0, 255, 0)),
                GradientStop::new(0.9, Rgba::rgb(0, 0, 0)),
            ],
        );
        assert_eq!(
            g.color_at(0.0),
            Some(Rgba::new(255, 0, 0, 0)),
            "before the first"
        );
        // Not premultiplied: the clear end keeps its red.
        assert_eq!(g.color_at(0.5), Some(Rgba::new(128, 0, 128, 100)));
        assert_eq!(g.color_at(0.75), Some(Rgba::rgb(0, 255, 0)), "a hard edge");
        assert_eq!(g.color_at(1.0), Some(Rgba::rgb(0, 0, 0)), "after the last");
        assert_eq!(g.solid(), None);
        let mut point = g.clone();
        point.to = point.from;
        assert_eq!(point.solid(), Some(Rgba::rgb(0, 0, 0)));
        assert_eq!(point.middle(), point.solid());
        assert_eq!(g.middle(), Some(Rgba::new(128, 0, 128, 100)));
    }

    #[test]
    fn an_accessible_range_clamps_what_is_asked() {
        let r = AccessibilityRange::new(0.95, 0.0, 1.0, 0.1).text("95%");
        assert_eq!(r.clamp(7.0), Some(1.0));
        assert_eq!(r.clamp(f64::NEG_INFINITY), Some(0.0));
        assert_eq!(r.clamp(f64::NAN), None);
        assert_eq!(r.stepped(true), Some(1.0));
        assert_eq!(r.stepped(false), Some(0.85));
        assert_eq!(r.words(), Some("95%"));
        assert_eq!(
            AccessibilityRange::new(3.0, 1.0, 9.0, 1.0)
                .text("3")
                .words(),
            None
        );
        // An empty range does not panic.
        assert_eq!(
            AccessibilityRange::new(0.0, 2.0, 1.0, 1.0).clamp(5.0),
            Some(2.0)
        );
    }

    #[test]
    fn a_gradients_points_lie_within_the_frame() {
        let stops = vec![
            GradientStop::new(0.0, Rgba::rgb(0, 0, 0)),
            GradientStop::new(1.0, Rgba::rgb(255, 255, 255)),
        ];
        let g = |from, to| LinearGradient::new(from, to, stops.clone());
        assert!(g((0.0, 0.0), (1.0, 1.0)).is_valid());
        assert!(g((0.5, 1.0), (0.0, 0.25)).is_valid());
        assert!(!g((-0.5, 0.0), (1.0, 0.0)).is_valid());
        assert!(!g((0.0, 0.0), (1.0, 2.0)).is_valid());
        assert!(!g((0.0, f32::NAN), (1.0, 0.0)).is_valid());
    }
}

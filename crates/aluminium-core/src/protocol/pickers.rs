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
}

/// Why [`Date::new`] or [`Time::new`] refused its parts.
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
        // Howard Hinnant's days-to-civil, over 400-year eras.
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = (doy - (153 * mp + 2) / 5 + 1) as u8;
        let month = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
        let year = i32::try_from(yoe + era * 400 + i64::from(month <= 2)).ok()?;
        Some(Self {
            date: Date { year, month, day },
            time: Time {
                hour: (rest / 3_600) as u8,
                minute: (rest % 3_600 / 60) as u8,
                second: (rest % 60) as u8,
            },
        })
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
/// interpolated in sRGB without premultiplied alpha. Gradients do not
/// animate.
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
}

/// A value assistive technology can read and adjust on a `Surface` with a
/// `Slider` or `SpinButton` role ([`Prop::AccessibilityRange`](super::Prop::AccessibilityRange)):
/// a drawn colour square, a colour panel's sliders, a date segment.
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

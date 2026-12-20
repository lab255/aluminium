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
    /// `None` unless the day exists.
    pub const fn new(year: i32, month: u8, day: u8) -> Option<Self> {
        if month == 0 || month > 12 || day == 0 || day > days_in_month(year, month) {
            return None;
        }
        Some(Self { year, month, day })
    }
}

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
    /// `None` unless it is a time of day.
    pub const fn new(hour: u8, minute: u8, second: u8) -> Option<Self> {
        if hour > 23 || minute > 59 || second > 59 {
            return None;
        }
        Some(Self {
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

    /// The civil date and time `seconds` after 1970-01-01 00:00:00, with no
    /// time zone (a Unix time gives UTC).
    pub fn from_unix_seconds(seconds: i64) -> Self {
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
        let year = (yoe + era * 400 + i64::from(month <= 2)) as i32;
        Self {
            date: Date { year, month, day },
            time: Time {
                hour: (rest / 3_600) as u8,
                minute: (rest % 3_600 / 60) as u8,
                second: (rest % 60) as u8,
            },
        }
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

    /// Whether a backend can draw it as the contract says: 2 to 16 stops
    /// with offsets ascending from 0 to 1, and finite points.
    pub fn is_valid(&self) -> bool {
        let finite = [self.from.0, self.from.1, self.to.0, self.to.1]
            .iter()
            .all(|v| v.is_finite());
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
        assert!(Date::new(2024, 2, 29).is_some());
        assert!(Date::new(2023, 2, 29).is_none());
        assert!(
            Date::new(1900, 2, 29).is_none(),
            "a century is not a leap year"
        );
        assert!(Date::new(2000, 2, 29).is_some(), "unless it divides by 400");
        assert!(Date::new(2026, 13, 1).is_none());
        assert!(Date::new(2026, 4, 31).is_none());
        assert!(
            Date::new(-44, 3, 15).is_some(),
            "proleptic: before year 1 too"
        );
        assert!(Time::new(23, 59, 59).is_some());
        assert!(Time::new(24, 0, 0).is_none());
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
        let at = |s| DateTime::from_unix_seconds(s);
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
    fn a_gradient_has_two_to_sixteen_ascending_stops() {
        let stop = |o| GradientStop::new(o, Rgba::rgb(0, 0, 0));
        let g = |stops| LinearGradient::new((0.0, 0.0), (1.0, 0.0), stops);
        assert!(g(vec![stop(0.0), stop(1.0)]).is_valid());
        assert!(!g(vec![stop(0.0)]).is_valid());
        assert!(!g((0..17).map(|i| stop(i as f32 / 16.0)).collect()).is_valid());
        assert!(!g(vec![stop(0.6), stop(0.4)]).is_valid());
        assert!(!g(vec![stop(0.0), stop(1.5)]).is_valid());
    }
}

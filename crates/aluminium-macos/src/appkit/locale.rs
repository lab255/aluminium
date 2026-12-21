//! How the user writes dates, and the time now
//! (`PlatformMetrics::calendar_locale` and `local_now`), from `NSLocale`,
//! `NSDateFormatter` and `NSTimeZone`.
//!
//! The current locale carries the choices System Settings makes on top of a
//! region: the first day of the week, the 24-hour clock and a custom date
//! format. The calendar is Gregorian whatever the user's is, as the core's
//! dates are.

use std::cell::RefCell;

use aluminium_core::metrics::{CalendarLocale, Weekday};
use aluminium_core::protocol::DateTime;
use objc2::rc::Retained;
use objc2_foundation::{
    ns_string, NSArray, NSCalendar, NSCalendarIdentifierGregorian, NSDate, NSDateFormatter,
    NSDateFormatterStyle, NSLocale, NSString, NSTimeZone,
};

thread_local! {
    /// The locale the test driver has the system use, in place of the
    /// user's.
    static SIMULATED: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Read `identifier` (`de_DE`) as the user's locale on this thread, or the
/// real one with `None`.
pub(super) fn simulate(identifier: Option<&str>) {
    SIMULATED.with(|s| *s.borrow_mut() = identifier.map(str::to_owned));
}

/// The user's locale.
pub(super) fn current() -> CalendarLocale {
    let simulated = SIMULATED.with(|s| s.borrow().clone());
    let locale = match simulated {
        Some(identifier) => NSLocale::localeWithLocaleIdentifier(&NSString::from_str(&identifier)),
        None => NSLocale::currentLocale(),
    };
    read(&locale)
}

/// The wall-clock time in the user's time zone.
pub(super) fn now() -> Option<DateTime> {
    let since = NSDate::now().timeIntervalSince1970().floor() as i64;
    let offset = NSTimeZone::localTimeZone().secondsFromGMT() as i64;
    DateTime::from_unix_seconds(since + offset)
}

/// How `locale` writes dates.
fn read(locale: &NSLocale) -> CalendarLocale {
    // SAFETY: a constant string Foundation exports.
    let gregorian = unsafe { NSCalendarIdentifierGregorian };
    let calendar = NSCalendar::calendarWithIdentifier(gregorian);
    let formatter = NSDateFormatter::new();
    formatter.setLocale(Some(locale));
    if let Some(calendar) = &calendar {
        calendar.setLocale(Some(locale));
        formatter.setCalendar(Some(calendar));
    }
    formatter.setDateStyle(NSDateFormatterStyle::ShortStyle);
    formatter.setTimeStyle(NSDateFormatterStyle::NoStyle);
    let short = formatter.dateFormat().to_string();
    let template = |template: &NSString| {
        NSDateFormatter::dateFormatFromTemplate_options_locale(template, 0, Some(locale))
            .map(|f| f.to_string())
    };
    let time = template(ns_string!("j")).unwrap_or_default();

    // An identifier's keywords (`en_US@rg=sgzzzz`) are Unicode's, not part
    // of a language tag's words.
    let identifier = locale.localeIdentifier().to_string();
    let language = identifier.split('@').next().unwrap_or_default();
    let mut read = CalendarLocale::new(language.replace('_', "-"))
        .with_short_date(&short)
        .with_time(&time);
    if let Some(calendar) = &calendar {
        // 1 is Sunday.
        let day = (calendar.firstWeekday() + 5) % 7;
        read.first_weekday = Weekday::ALL[day];
    }
    let names = &mut read.names;
    set(&mut names.months, formatter.monthSymbols());
    set(
        &mut names.standalone_months,
        formatter.standaloneMonthSymbols(),
    );
    let weekdays = formatter.standaloneWeekdaySymbols();
    let short_weekdays = formatter.shortStandaloneWeekdaySymbols();
    set(&mut names.weekdays, weekdays);
    set(&mut names.short_weekdays, short_weekdays);
    // The formatter's weeks start on Sunday.
    names.weekdays.rotate_left(1);
    names.short_weekdays.rotate_left(1);
    names.day_periods = [
        formatter.AMSymbol().to_string(),
        formatter.PMSymbol().to_string(),
    ];
    if let Some(long) = template(ns_string!("yMMMMd")) {
        names.long_date = long;
    }
    if let Some(month) = template(ns_string!("yMMMM")) {
        names.month_year = month;
    }
    read
}

/// Fill `names` from a formatter's list, when it has as many.
fn set<const N: usize>(names: &mut [String; N], from: Retained<NSArray<NSString>>) {
    let from: Vec<String> = from.iter().map(|s| s.to_string()).collect();
    if let Ok(from) = from.try_into() {
        *names = from;
    }
}

//! How the user writes dates, and the time now
//! (`PlatformMetrics::calendar_locale` and `local_now`), from
//! `GetLocaleInfoEx` and `GetLocalTime`.
//!
//! The user's locale carries what they changed in Region settings: their
//! own formats, clock and first day of the week. Windows broadcasts
//! `WM_SETTINGCHANGE` after a change, and `environment::refresh` compares
//! the locale then.

use aluminium_core::metrics::{CalendarLocale, Weekday};
use aluminium_core::protocol::{Date, DateTime, Time};

use crate::date_patterns::{standalone_month, unicode_pattern, without_weekday};

use windows::core::PCWSTR;
use windows::Win32::Globalization::{
    GetLocaleInfoEx, LOCALE_IFIRSTDAYOFWEEK, LOCALE_NOUSEROVERRIDE, LOCALE_RETURN_GENITIVE_NAMES,
    LOCALE_S1159, LOCALE_S2359, LOCALE_SABBREVDAYNAME1, LOCALE_SDAYNAME1, LOCALE_SLONGDATE,
    LOCALE_SMONTHNAME1, LOCALE_SNAME, LOCALE_SSHORTDATE, LOCALE_SSHORTTIME, LOCALE_STIMEFORMAT,
    LOCALE_SYEARMONTH,
};
use windows::Win32::System::SystemInformation::GetLocalTime;

#[cfg(test)]
thread_local! {
    /// The locale a test has the system use on this thread, in place of the
    /// user's.
    static SIMULATED: std::cell::RefCell<Option<&'static str>> =
        const { std::cell::RefCell::new(None) };
}

/// Read `name` (`de-DE`) as the user's locale on this thread, or the real
/// one with `None`.
#[cfg(test)]
pub(super) fn simulate(name: Option<&'static str>) {
    SIMULATED.with(|s| *s.borrow_mut() = name);
}

#[cfg(test)]
thread_local! {
    /// How often the locale was read on this thread.
    static READS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// How often the locale was read on this thread so far.
#[cfg(test)]
pub(super) fn reads() -> u32 {
    READS.with(std::cell::Cell::get)
}

/// The user's locale.
pub(super) fn current() -> CalendarLocale {
    #[cfg(test)]
    READS.with(|n| n.set(n.get() + 1));
    #[cfg(test)]
    if let Some(name) = SIMULATED.with(|s| *s.borrow()) {
        let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
        return read(PCWSTR(wide.as_ptr()));
    }
    // `LOCALE_NAME_USER_DEFAULT`.
    read(PCWSTR::null())
}

/// The wall-clock time in the user's time zone.
pub(super) fn now() -> Option<DateTime> {
    // SAFETY: a plain query.
    let now = unsafe { GetLocalTime() };
    let date = Date::new(
        i32::from(now.wYear),
        u8::try_from(now.wMonth).ok()?,
        u8::try_from(now.wDay).ok()?,
    )
    .ok()?;
    let time = Time::new(
        u8::try_from(now.wHour).ok()?,
        u8::try_from(now.wMinute).ok()?,
        // A leap second is no time of day.
        u8::try_from(now.wSecond.min(59)).ok()?,
    )
    .ok()?;
    Some(DateTime::new(date, time))
}

/// One of `locale`'s strings.
fn info(locale: PCWSTR, what: u32) -> Option<String> {
    // Longest: a pattern, 80 units with its terminator.
    let mut buffer = [0u16; 128];
    // SAFETY: `locale` is null (the user's) or a NUL-terminated name, and
    // the buffer's own length is given.
    let length = unsafe { GetLocaleInfoEx(locale, what, Some(&mut buffer)) };
    // The length counts the terminator; 0 is a failure.
    let length = usize::try_from(length).ok()?.checked_sub(1)?;
    Some(String::from_utf16_lossy(&buffer[..length]))
}

/// How `locale` writes dates.
fn read(locale: PCWSTR) -> CalendarLocale {
    let text = |what| info(locale, what).filter(|t| !t.is_empty());
    let language = text(LOCALE_SNAME).unwrap_or_else(|| "en".into());
    let mut read = CalendarLocale::new(language);
    // The locale's own patterns, then the user's: one the core cannot
    // read leaves the locale's in place, never a guess.
    for flags in [LOCALE_NOUSEROVERRIDE, 0] {
        let pattern = |what: u32| text(what | flags).map(|p| unicode_pattern(&p));
        if let Some(short) = pattern(LOCALE_SSHORTDATE) {
            read = read.with_short_date(&without_weekday(&short));
        }
        if let Some(time) = pattern(LOCALE_SSHORTTIME) {
            read = read.with_time(&time);
        }
        if let Some(time) = pattern(LOCALE_STIMEFORMAT) {
            read = read.with_time_and_seconds(&time);
        }
    }
    // 0 is Monday.
    if let Some(day) = text(LOCALE_IFIRSTDAYOFWEEK).and_then(|d| d.parse::<usize>().ok()) {
        read.first_weekday = Weekday::ALL[day % 7];
    }
    let set = |names: &mut [String], first: u32, flags: u32| {
        for (what, name) in (first..).zip(names) {
            if let Some(text) = text(what | flags) {
                *name = text;
            }
        }
    };
    let names = &mut read.names;
    set(&mut names.standalone_months, LOCALE_SMONTHNAME1, 0);
    names.months = names.standalone_months.clone();
    set(
        &mut names.months,
        LOCALE_SMONTHNAME1,
        LOCALE_RETURN_GENITIVE_NAMES,
    );
    // From Monday, as the core's.
    set(&mut names.weekdays, LOCALE_SDAYNAME1, 0);
    set(&mut names.short_weekdays, LOCALE_SABBREVDAYNAME1, 0);
    // A 24-hour locale may have none: the English ones stay, for an app
    // that asks for a 12-hour clock.
    set(&mut names.day_periods[..1], LOCALE_S1159, 0);
    set(&mut names.day_periods[1..], LOCALE_S2359, 0);
    if let Some(long) = text(LOCALE_SLONGDATE) {
        names.long_date = without_weekday(&long);
    }
    if let Some(month) = text(LOCALE_SYEARMONTH) {
        names.month_year = standalone_month(&month);
    }
    read
}

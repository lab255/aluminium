//! How the user writes dates, and the time now
//! (`PlatformMetrics::calendar_locale` and `local_now`), from the C
//! library's `LC_TIME` locale and GLib's clock.
//!
//! `gtk_init` sets the process's locale from the environment, and GTK's own
//! calendar reads this one. A desktop's change of region reaches an app when
//! it next starts, as every GTK app's; the locale is read again with each
//! report of the environment, so an app that calls `setlocale` itself is
//! followed then.
//!
//! `LC_TIME` has no pattern for a date in full without its weekday or in
//! numbers without one, so [`long_date`] writes it as the language does.

use aluminium_core::metrics::{CalendarLocale, DateOrder, Weekday};
use aluminium_core::protocol::{Date, DateTime, Time};
use gtk4::glib;
use std::ffi::{c_char, c_int, CStr};

extern "C" {
    fn nl_langinfo(item: c_int) -> *mut c_char;
    fn setlocale(category: c_int, locale: *const c_char) -> *mut c_char;
}

const LC_TIME: c_int = 2;

/// `langinfo.h`'s items, in glibc's numbering and in musl's, which agree.
const ABDAY_1: c_int = 0x20000;
const DAY_1: c_int = 0x20007;
const MON_1: c_int = 0x2001A;
const AM_STR: c_int = 0x20026;
const PM_STR: c_int = 0x20027;
const D_FMT: c_int = 0x20029;
const T_FMT: c_int = 0x2002A;
const T_FMT_AMPM: c_int = 0x2002B;

/// glibc's own: the day its weeks are counted from, the first day of the
/// week from it, and the months' names on their own (`ALTMON_1`).
#[cfg(target_env = "gnu")]
mod gnu {
    use std::ffi::c_int;
    pub const WEEK_1STDAY: c_int = 0x20066;
    pub const FIRST_WEEKDAY: c_int = 0x20068;
    pub const ALTMON_1: c_int = 0x2006F;
}

/// `item` of the current locale. `None` if it is empty or not UTF-8, which
/// GTK asks of a locale.
fn info(item: c_int) -> Option<String> {
    // SAFETY: a plain query of the current locale; the string stays valid
    // until the next call or locale change, and is copied here, on the main
    // thread, before either.
    let text = unsafe {
        let text = nl_langinfo(item);
        (!text.is_null()).then(|| CStr::from_ptr(text).to_owned())
    }?;
    text.into_string().ok().filter(|t| !t.is_empty())
}

/// The name of the `LC_TIME` locale: `de_DE.UTF-8`.
fn name() -> Option<String> {
    // SAFETY: a null locale only asks; the answer is copied at once.
    unsafe {
        let name = setlocale(LC_TIME, std::ptr::null());
        (!name.is_null()).then(|| CStr::from_ptr(name).to_string_lossy().into_owned())
    }
}

/// The user's locale. With none set (`C`, `POSIX`), the core's.
pub(super) fn current() -> CalendarLocale {
    let name = name().unwrap_or_default();
    let tag = name.split(['.', '@']).next().unwrap_or_default();
    if matches!(tag, "" | "C" | "POSIX") {
        return CalendarLocale::default();
    }
    let mut read = CalendarLocale::new(tag.replace('_', "-"));
    if let Some(date) = info(D_FMT) {
        read = read.with_short_date(&letters(&date));
    }
    // A time with its seconds, and the hour, minutes and AM or PM as they
    // stand in it. One the core cannot read leaves the core's own.
    if let Some(time) = info(T_FMT).map(|t| letters(&t)) {
        read = read.with_time(&time).with_time_and_seconds(&time);
    }
    if let Some(day) = first_weekday() {
        read.first_weekday = day;
    }
    let set = |names: &mut [String], first: c_int| {
        for (item, name) in (first..).zip(names) {
            if let Some(text) = info(item) {
                *name = text;
            }
        }
    };
    let names = &mut read.names;
    set(&mut names.months, MON_1);
    names.standalone_months = names.months.clone();
    #[cfg(target_env = "gnu")]
    set(&mut names.standalone_months, gnu::ALTMON_1);
    set(&mut names.weekdays, DAY_1);
    set(&mut names.short_weekdays, ABDAY_1);
    // The C library's weeks start on Sunday.
    names.weekdays.rotate_left(1);
    names.short_weekdays.rotate_left(1);
    // A 24-hour locale may have none: the English ones stay, for an app
    // that asks for a 12-hour clock.
    set(&mut names.day_periods[..1], AM_STR);
    set(&mut names.day_periods[1..], PM_STR);
    let (long, month) = long_date(&read.language, read.date_order);
    read.names.long_date = long.into();
    read.names.month_year = month.into();
    read
}

/// The first day of the week, as `GtkCalendar` works it out.
#[cfg(target_env = "gnu")]
fn first_weekday() -> Option<Weekday> {
    // SAFETY: glibc answers the first item with a number in place of the
    // pointer, and the second with a pointer to one byte.
    let (origin, first) = unsafe {
        let origin = nl_langinfo(gnu::WEEK_1STDAY) as usize as u32;
        let first = nl_langinfo(gnu::FIRST_WEEKDAY);
        // `c_char` is `i8` on x86-64 and `u8` on ARM, where the cast does nothing.
        #[allow(clippy::unnecessary_cast)]
        let first = (!first.is_null()).then(|| *first as u8)?;
        (origin, first)
    };
    // The day the week's days are numbered from, as a date: 30 November
    // 1997 was a Sunday, 1 December a Monday.
    let monday_first = match origin {
        19_971_130 => 6,
        19_971_201 => 0,
        _ => return None,
    };
    let first = usize::from(first).checked_sub(1)?;
    Some(Weekday::ALL[(monday_first + first) % 7])
}

#[cfg(not(target_env = "gnu"))]
fn first_weekday() -> Option<Weekday> {
    None
}

/// `strftime`'s pattern in Unicode's letters: every part of a date or a
/// time where it stands, AM and PM too, and the text between them, a word
/// in quotes. A weekday, a time zone and what else a field has no part for
/// are left out.
fn letters(format: &str) -> String {
    let mut out = Letters::default();
    let mut chars = format.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.text(c);
            continue;
        }
        // glibc's flags: `%-d`, `%Ey`, `%Od`.
        let kind = chars.find(|c| !matches!(c, '-' | '_' | '^' | '#' | '0' | 'E' | 'O'));
        let pattern = match kind {
            Some('d' | 'e') => "dd",
            Some('m') => "MM",
            Some('b' | 'B' | 'h') => "MMM",
            Some('y' | 'Y' | 'G' | 'g') => "y",
            Some('D') => "MM/dd/y",
            Some('F') => "y-MM-dd",
            Some('H' | 'k') => "HH",
            Some('I' | 'l') => "h",
            Some('M') => "mm",
            Some('S') => "ss",
            Some('R') => "HH:mm",
            Some('T') => "HH:mm:ss",
            Some('p' | 'P') => "a",
            Some('r') => {
                // The locale's 12-hour clock, which a 24-hour one lacks.
                match info(T_FMT_AMPM).filter(|f| !f.contains("%r") && !f.contains("%H")) {
                    Some(ampm) => {
                        out.close();
                        out.out.push_str(&letters(&ampm));
                        continue;
                    }
                    None => "HH:mm:ss",
                }
            }
            Some('%') => {
                out.text('%');
                continue;
            }
            _ => "",
        };
        out.letters(pattern);
    }
    out.close();
    out.out
}

/// [`letters`]' output, with its text quoted where it has letters.
#[derive(Default)]
struct Letters {
    out: String,
    quoted: bool,
}

impl Letters {
    fn text(&mut self, c: char) {
        if c == '\'' {
            // A quote is two, in quotes or not.
            self.out.push_str("''");
            return;
        }
        if c.is_alphabetic() != self.quoted {
            self.out.push('\'');
            self.quoted = !self.quoted;
        }
        self.out.push(c);
    }

    fn letters(&mut self, pattern: &str) {
        self.close();
        self.out.push_str(pattern);
    }

    fn close(&mut self) {
        if self.quoted {
            self.out.push('\'');
            self.quoted = false;
        }
    }
}

/// How `language` writes a date in full, and a month: Unicode's patterns.
fn long_date(language: &str, order: DateOrder) -> (&'static str, &'static str) {
    let base = language.split('-').next().unwrap_or_default();
    match base {
        "ja" | "zh" | "yue" => ("y年M月d日", "y年M月"),
        "ko" => ("y년 M월 d일", "y년 M월"),
        "hu" => ("y. MMMM d.", "y. LLLL"),
        "lt" => ("y 'm'. MMMM d 'd'.", "y 'm'. LLLL"),
        "lv" => ("y. 'gada' d. MMMM", "y. 'gada' LLLL"),
        "de" | "da" | "nb" | "nn" | "fi" | "cs" | "sk" | "sl" | "hr" | "bs" | "sr" | "et"
        | "is" | "fo" => ("d. MMMM y", "LLLL y"),
        "es" | "pt" | "gl" => ("d 'de' MMMM 'de' y", "LLLL 'de' y"),
        _ => match order {
            DateOrder::MonthDayYear => ("MMMM d, y", "LLLL y"),
            _ => ("d MMMM y", "LLLL y"),
        },
    }
}

/// The wall-clock time in the user's time zone.
pub(super) fn now() -> Option<DateTime> {
    let now = glib::DateTime::now_local().ok()?;
    let part = |n: i32| u8::try_from(n).ok();
    let date = Date::new(now.year(), part(now.month())?, part(now.day_of_month())?).ok()?;
    let time = Time::new(
        part(now.hour())?,
        part(now.minute())?,
        // A leap second is no time of day.
        part(now.second().min(59))?,
    )
    .ok()?;
    Some(DateTime::new(date, time))
}

#[cfg(test)]
mod tests {
    use super::letters;

    #[test]
    fn strftime_patterns_become_unicodes() {
        for (from, to) in [
            ("%d.%m.%Y", "dd.MM.y"),
            ("%m/%d/%Y", "MM/dd/y"),
            ("%d %b, %Y", "dd MMM, y"),
            ("%Y年%m月%d日", "y'年'MM'月'dd'日'"),
            ("%-d/%Om/%Ey", "dd/MM/y"),
            ("%Z %I:%M:%S %p", " h:mm:ss a"),
            ("%T", "HH:mm:ss"),
            ("%H h %M", "HH 'h' mm"),
            ("%Y년 %m월 %d일", "y'년' MM'월' dd'일'"),
            ("%p %I시 %M분 %S초", "a h'시' mm'분' ss'초'"),
            ("%H.%M", "HH.mm"),
            ("%A %d %B", " dd MMM"),
            ("%Hh%M", "HH'h'mm"),
            ("%d '%m", "dd ''MM"),
        ] {
            assert_eq!(letters(from), to, "{from}");
        }
    }
}

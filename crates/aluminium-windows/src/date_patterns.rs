//! Windows' date patterns (`dddd, d. MMMM yyyy`) as the core writes them.
//!
//! None of this touches the `windows` crate, so it is tested on every host.

/// A long date pattern without its weekday: `dddd, d. MMMM yyyy` becomes
/// `d. MMMM yyyy`. What joined the weekday to the rest goes with it.
pub(crate) fn without_weekday(pattern: &str) -> String {
    let mut out = String::new();
    let mut quoted = false;
    let mut chars = pattern.chars().peekable();
    // What stood before a weekday that has nothing after it is a join too.
    let mut join = None;
    while let Some(c) = chars.next() {
        if c == '\'' {
            quoted = !quoted;
            out.push(c);
            continue;
        }
        if c != 'd' || quoted {
            out.push(c);
            continue;
        }
        let mut run = 1;
        while chars.next_if_eq(&'d').is_some() {
            run += 1;
        }
        if run < 3 {
            out.extend(std::iter::repeat_n('d', run));
            continue;
        }
        join = Some(out.trim_end_matches(is_join).len());
        while chars.next_if(|c| is_join(*c)).is_some() {}
    }
    match join {
        // Last: `yyyy. MMMM d., dddd`.
        Some(end) if out[end..].chars().all(is_join) => out.truncate(end),
        _ => {}
    }
    // An East Asian weekday stands in brackets; brackets in quotes are a
    // word's.
    without_empty_brackets(&out).trim().to_owned()
}

/// `pattern` without the brackets left empty outside its quotes.
fn without_empty_brackets(pattern: &str) -> String {
    let mut out = String::new();
    let mut quoted = false;
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\'' {
            quoted = !quoted;
        }
        let close = match c {
            '(' => ')',
            '（' => '）',
            _ => '\0',
        };
        if !quoted && close != '\0' && chars.next_if_eq(&close).is_some() {
            continue;
        }
        out.push(c);
    }
    out
}

/// A Windows date or time pattern in the letters the core reads (Unicode's,
/// `CalendarLocale::with_short_date` and `with_time`): `tt` and `t` for
/// AM and PM become `a`, and an era (`g`) goes with what joins it. The
/// rest is the same in both: `yyyy`, `M`, `d`, `H`, `h`, `mm`, `ss`, and
/// text in quotes.
pub(crate) fn unicode_pattern(pattern: &str) -> String {
    let mut out = String::new();
    let mut quoted = false;
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\'' {
            quoted = !quoted;
            out.push(c);
            continue;
        }
        if quoted || !matches!(c, 't' | 'g') {
            out.push(c);
            continue;
        }
        while chars.next_if_eq(&c).is_some() {}
        match c {
            't' => out.push('a'),
            _ => {
                let end = out.trim_end_matches(is_join).len();
                if end == 0 {
                    while chars.next_if(|c| is_join(*c)).is_some() {}
                }
                out.truncate(end);
            }
        }
    }
    out
}

fn is_join(c: char) -> bool {
    c.is_whitespace() || matches!(c, ',' | '،' | '、')
}

/// A year and month pattern with the month's own name: `MMMM yyyy` becomes
/// `LLLL yyyy`. Windows has the two names apart, not two letters.
pub(crate) fn standalone_month(pattern: &str) -> String {
    let mut quoted = false;
    pattern
        .chars()
        .map(|c| {
            quoted ^= c == '\'';
            match c {
                'M' if !quoted => 'L',
                c => c,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_date_loses_its_weekday() {
        for (from, to) in [
            ("dddd, d. MMMM yyyy", "d. MMMM yyyy"),
            ("dddd, MMMM d, yyyy", "MMMM d, yyyy"),
            ("dd MMMM yyyy", "dd MMMM yyyy"),
            ("yyyy. MMMM d., dddd", "yyyy. MMMM d."),
            ("yyyy'年'M'月'd'日' dddd", "yyyy'年'M'月'd'日'"),
            ("yyyy'年'M'月'd'日'(dddd)", "yyyy'年'M'月'd'日'"),
            ("dddd, d' de 'MMMM' de 'yyyy", "d' de 'MMMM' de 'yyyy"),
            ("dddd، d MMMM، yyyy", "d MMMM، yyyy"),
            ("ddd d MMM yyyy", "d MMM yyyy"),
            ("'dddd' d MMMM", "'dddd' d MMMM"),
            ("yyyy '()' MMMM d, dddd", "yyyy '()' MMMM d"),
            ("yyyy'年'M'月'd'日'（dddd）", "yyyy'年'M'月'd'日'"),
        ] {
            assert_eq!(without_weekday(from), to, "{from}");
        }
    }

    #[test]
    fn a_windows_pattern_is_written_in_unicodes_letters() {
        for (from, to) in [
            ("tt h.mm", "a h.mm"),
            ("h:mm tt", "h:mm a"),
            ("t h:mm", "a h:mm"),
            ("HH:mm:ss", "HH:mm:ss"),
            ("H' h 'mm", "H' h 'mm"),
            ("hh:mm 'tt'", "hh:mm 'tt'"),
            ("yyyy/dd/MM", "yyyy/dd/MM"),
            ("gg yyyy/M/d", "yyyy/M/d"),
            ("yyyy/M/d gg", "yyyy/M/d"),
        ] {
            assert_eq!(unicode_pattern(from), to, "{from}");
        }
    }

    /// What the user set in Region settings is how the field writes a date
    /// and a time: the year, day and month in that order, and AM and PM
    /// first with a full stop between the hour and the minutes.
    #[test]
    fn a_users_own_formats_are_the_fields() {
        use aluminium_core::metrics::{CalendarLocale, DateOrder, HourCycle};
        use aluminium_core::protocol::Time;
        let read = CalendarLocale::default()
            .with_short_date(&unicode_pattern("M/d/yyyy"))
            .with_short_date(&unicode_pattern("yyyy/dd/MM"))
            .with_time(&unicode_pattern("h:mm tt"))
            .with_time(&unicode_pattern("tt h.mm"))
            .with_time_and_seconds(&unicode_pattern("tt h.mm.ss"));
        assert_eq!(read.date_order, DateOrder::YearDayMonth);
        assert_eq!(read.hour_cycle, HourCycle::H12);
        let time = Time::new(21, 5, 7).unwrap();
        assert_eq!(read.short_time(time, false), "PM 9.05");
        assert_eq!(read.short_time(time, true), "PM 9.05.07");
        // One the core cannot read leaves the locale's.
        let kept = read.clone().with_time(&unicode_pattern("h 'o''clock'"));
        assert_eq!(kept.short_time(time, false), "PM 9.05");
    }

    #[test]
    fn a_month_on_its_own_takes_its_own_name() {
        assert_eq!(standalone_month("MMMM yyyy"), "LLLL yyyy");
        assert_eq!(standalone_month("MMMM' de 'yyyy"), "LLLL' de 'yyyy");
        assert_eq!(standalone_month("yyyy'M'M"), "yyyy'M'L");
    }
}

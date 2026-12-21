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
    // An East Asian weekday stands in brackets.
    let out = out.replace("()", "").replace("（）", "");
    out.trim().to_owned()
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
        ] {
            assert_eq!(without_weekday(from), to, "{from}");
        }
    }

    #[test]
    fn a_month_on_its_own_takes_its_own_name() {
        assert_eq!(standalone_month("MMMM yyyy"), "LLLL yyyy");
        assert_eq!(standalone_month("MMMM' de 'yyyy"), "LLLL' de 'yyyy");
        assert_eq!(standalone_month("yyyy'M'M"), "yyyy'M'L");
    }
}

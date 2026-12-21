//! What a locale calls the parts of a date: the month and day names the
//! system gives, the picker's own words, and the patterns a full date and
//! a month are written in.

use crate::metrics::{CalendarLocale, DateOrder, HourCycle, Weekday};
use crate::protocol::{Date, DateTime, Time};

/// The names a locale gives months and days, as the system has them.
/// English unless set.
#[derive(Clone, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub struct CalendarNames {
    /// The months as they stand beside a day (`15 января`), from January.
    pub months: [String; 12],
    /// The months on their own (`январь 2026`), from January. The same as
    /// `months` in most languages.
    pub standalone_months: [String; 12],
    /// The days of the week, from Monday.
    pub weekdays: [String; 7],
    /// Their abbreviations, from Monday: a calendar's column headings.
    pub short_weekdays: [String; 7],
    /// The halves of a 12-hour day: `AM`, `PM`.
    pub day_periods: [String; 2],
    /// How a full date is written, in Unicode's date letters: `d` or `dd`
    /// the day, `M` or `MM` the month's number, `MMMM` its name, `y` the
    /// year, other text as it is, and letters between `'` quotes.
    pub long_date: String,
    /// How a month is written: `LLLL` (the name on its own) or `MMMM`,
    /// `M` and `y`, as `long_date`.
    pub month_year: String,
}

fn owned<const N: usize>(names: [&str; N]) -> [String; N] {
    names.map(str::to_owned)
}

impl Default for CalendarNames {
    fn default() -> Self {
        let months = owned([
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ]);
        CalendarNames {
            standalone_months: months.clone(),
            months,
            weekdays: owned([
                "Monday",
                "Tuesday",
                "Wednesday",
                "Thursday",
                "Friday",
                "Saturday",
                "Sunday",
            ]),
            short_weekdays: owned(["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]),
            day_periods: owned(["AM", "PM"]),
            long_date: "d MMMM y".into(),
            month_year: "LLLL y".into(),
        }
    }
}

macro_rules! words {
    ($($(#[$doc:meta])* $field:ident),* $(,)?) => {
        /// The date picker's own words: what it calls its parts and
        /// buttons, for assistive technology and the empty picker's title.
        /// [`CalendarWords::for_language`] has them for the languages
        /// Aluminium knows; an app sets any of them itself.
        #[derive(Clone, PartialEq, Eq, Debug)]
        #[non_exhaustive]
        pub struct CalendarWords {
            $($(#[$doc])* pub $field: String,)*
        }

        impl CalendarWords {
            fn from_row(row: [&str; WORDS]) -> Self {
                let [$($field),*] = row.map(str::to_owned);
                CalendarWords { $($field),* }
            }
        }
    };
}

words! {
    day,
    month,
    year,
    hour,
    minute,
    second,
    /// Names the segment that holds AM or PM.
    day_period,
    previous_month,
    next_month,
    /// Names the button that opens the calendar.
    open_calendar,
    /// Describes the current day in a calendar.
    today,
    /// Describes a day that cannot be chosen.
    unavailable,
    /// Names the button that empties an optional picker.
    clear_date,
    /// An empty optional picker's title.
    no_date,
    /// Names the column of week numbers.
    week,
}

/// How many words a language has.
const WORDS: usize = 15;

/// The words, by language. A row is in [`CalendarWords`]' order.
#[rustfmt::skip]
const LANGUAGES: &[(&str, [&str; WORDS])] = &[
    ("en", ["Day", "Month", "Year", "Hour", "Minute", "Second", "AM or PM", "Previous month", "Next month", "Open calendar", "Today", "Unavailable", "Clear date", "No date", "Week"]),
    ("de", ["Tag", "Monat", "Jahr", "Stunde", "Minute", "Sekunde", "Tageshälfte", "Vorheriger Monat", "Nächster Monat", "Kalender öffnen", "Heute", "Nicht verfügbar", "Datum löschen", "Kein Datum", "Woche"]),
    ("fr", ["Jour", "Mois", "Année", "Heure", "Minute", "Seconde", "Matin ou après-midi", "Mois précédent", "Mois suivant", "Ouvrir le calendrier", "Aujourd’hui", "Indisponible", "Effacer la date", "Aucune date", "Semaine"]),
    ("es", ["Día", "Mes", "Año", "Hora", "Minuto", "Segundo", "a. m. o p. m.", "Mes anterior", "Mes siguiente", "Abrir calendario", "Hoy", "No disponible", "Borrar fecha", "Sin fecha", "Semana"]),
    ("it", ["Giorno", "Mese", "Anno", "Ora", "Minuto", "Secondo", "AM o PM", "Mese precedente", "Mese successivo", "Apri calendario", "Oggi", "Non disponibile", "Cancella data", "Nessuna data", "Settimana"]),
    ("pt", ["Dia", "Mês", "Ano", "Hora", "Minuto", "Segundo", "AM ou PM", "Mês anterior", "Próximo mês", "Abrir calendário", "Hoje", "Indisponível", "Limpar data", "Sem data", "Semana"]),
    ("nl", ["Dag", "Maand", "Jaar", "Uur", "Minuut", "Seconde", "AM of PM", "Vorige maand", "Volgende maand", "Kalender openen", "Vandaag", "Niet beschikbaar", "Datum wissen", "Geen datum", "Week"]),
    ("sv", ["Dag", "Månad", "År", "Timme", "Minut", "Sekund", "FM eller EM", "Föregående månad", "Nästa månad", "Öppna kalender", "I dag", "Inte tillgänglig", "Rensa datum", "Inget datum", "Vecka"]),
    ("pl", ["Dzień", "Miesiąc", "Rok", "Godzina", "Minuta", "Sekunda", "AM lub PM", "Poprzedni miesiąc", "Następny miesiąc", "Otwórz kalendarz", "Dzisiaj", "Niedostępny", "Wyczyść datę", "Brak daty", "Tydzień"]),
    ("ru", ["День", "Месяц", "Год", "Час", "Минута", "Секунда", "AM или PM", "Предыдущий месяц", "Следующий месяц", "Открыть календарь", "Сегодня", "Недоступно", "Очистить дату", "Нет даты", "Неделя"]),
    ("tr", ["Gün", "Ay", "Yıl", "Saat", "Dakika", "Saniye", "ÖÖ veya ÖS", "Önceki ay", "Sonraki ay", "Takvimi aç", "Bugün", "Kullanılamıyor", "Tarihi temizle", "Tarih yok", "Hafta"]),
    ("ar", ["اليوم", "الشهر", "السنة", "الساعة", "الدقيقة", "الثانية", "ص أو م", "الشهر السابق", "الشهر التالي", "فتح التقويم", "اليوم الحالي", "غير متاح", "مسح التاريخ", "بلا تاريخ", "الأسبوع"]),
    ("ja", ["日", "月", "年", "時", "分", "秒", "午前または午後", "前の月", "次の月", "カレンダーを開く", "今日", "選択できません", "日付を消去", "日付なし", "週"]),
    ("ko", ["일", "월", "연도", "시", "분", "초", "오전 또는 오후", "이전 달", "다음 달", "캘린더 열기", "오늘", "선택할 수 없음", "날짜 지우기", "날짜 없음", "주"]),
    ("zh", ["日", "月", "年", "时", "分", "秒", "上午或下午", "上个月", "下个月", "打开日历", "今天", "不可用", "清除日期", "无日期", "周"]),
    ("zh-hant", ["日", "月", "年", "時", "分", "秒", "上午或下午", "上個月", "下個月", "打開行事曆", "今天", "無法使用", "清除日期", "無日期", "週"]),
];

impl Default for CalendarWords {
    fn default() -> Self {
        CalendarWords::for_language("en")
    }
}

impl CalendarWords {
    /// The words of a BCP 47 `language` (`de`, `pt-BR`), or English for a
    /// language Aluminium has none for.
    pub fn for_language(language: &str) -> Self {
        let tag = language.replace('_', "-").to_ascii_lowercase();
        let mut parts = tag.split('-');
        let base = parts.next().unwrap_or_default();
        // Chinese is written two ways; the region says which when the
        // script does not.
        let traditional = base == "zh" && parts.any(|p| matches!(p, "hant" | "tw" | "hk" | "mo"));
        let key = if traditional { "zh-hant" } else { base };
        let row = LANGUAGES
            .iter()
            .find(|(l, _)| *l == key)
            .unwrap_or(&LANGUAGES[0]);
        CalendarWords::from_row(row.1)
    }
}

/// `pattern`'s letters replaced by the parts of `date` (see
/// [`CalendarNames::long_date`]). A letter it does not know is dropped.
fn write_pattern(pattern: &str, date: Date, names: &CalendarNames) -> String {
    let month = usize::from(date.month.clamp(1, 12)) - 1;
    let mut out = String::new();
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\'' {
            // `''` is a quote; `'text'` is text.
            if chars.next_if_eq(&'\'').is_some() {
                out.push('\'');
                continue;
            }
            out.extend(chars.by_ref().take_while(|c| *c != '\''));
            continue;
        }
        if !c.is_ascii_alphabetic() {
            out.push(c);
            continue;
        }
        let mut run = 1;
        while chars.next_if_eq(&c).is_some() {
            run += 1;
        }
        match (c, run) {
            ('d', 2) => out.push_str(&format!("{:02}", date.day)),
            ('d', _) => out.push_str(&date.day.to_string()),
            ('M' | 'L', 1) => out.push_str(&date.month.to_string()),
            ('M' | 'L', 2) => out.push_str(&format!("{:02}", date.month)),
            ('M', _) => out.push_str(&names.months[month]),
            ('L', _) => out.push_str(&names.standalone_months[month]),
            ('y' | 'u', _) => out.push_str(&date.year.to_string()),
            _ => {}
        }
    }
    out.trim().to_owned()
}

/// A date pattern's letters, and what stands between them, without its
/// quoted text.
fn pattern_letters(pattern: &str) -> (Vec<char>, Vec<char>) {
    pattern
        .split('\'')
        .step_by(2)
        .flat_map(str::chars)
        .partition(char::is_ascii_alphabetic)
}

impl CalendarLocale {
    /// The locale `language` (a BCP 47 tag) with its words
    /// ([`CalendarWords::for_language`]) and everything else as in
    /// [`CalendarLocale::default`]: set the fields that differ. Month and
    /// day names are the system's to give ([`CalendarNames`]).
    pub fn new(language: impl Into<String>) -> Self {
        let language = language.into();
        CalendarLocale {
            words: CalendarWords::for_language(&language),
            language,
            ..CalendarLocale::default()
        }
    }

    /// This locale with its numeric dates written as `pattern`, in
    /// Unicode's date letters (`dd.MM.y`, `M/d/yy`): sets
    /// [`date_order`](CalendarLocale::date_order) and
    /// [`date_separator`](CalendarLocale::date_separator). For a backend,
    /// whose platform gives a pattern. One that names the month
    /// (`d MMM y`), or puts words between its parts (`y年M月d日`), gives its
    /// order and `/`. One without all three parts changes nothing.
    pub fn with_short_date(mut self, pattern: &str) -> Self {
        let (letters, between) = pattern_letters(pattern);
        let at = |set: &str| letters.iter().position(|c| set.contains(*c));
        let (Some(day), Some(month), Some(year)) = (at("d"), at("ML"), at("yu")) else {
            return self;
        };
        self.date_order = match (year < day, month < day) {
            (true, _) => DateOrder::YearMonthDay,
            (false, true) => DateOrder::MonthDayYear,
            (false, false) => DateOrder::DayMonthYear,
        };
        self.date_separator = between
            .into_iter()
            .find(|c| matches!(c, '/' | '.' | '-'))
            .unwrap_or('/');
        self
    }

    /// This locale with the clock of `pattern`, in Unicode's time letters
    /// (`HH:mm`, `h:mm a`): sets [`hour_cycle`](CalendarLocale::hour_cycle).
    /// For a backend, as [`with_short_date`](CalendarLocale::with_short_date).
    pub fn with_time(mut self, pattern: &str) -> Self {
        let (letters, _) = pattern_letters(pattern);
        self.hour_cycle = match letters.iter().any(|c| matches!(c, 'h' | 'K')) {
            true => HourCycle::H12,
            false => HourCycle::H24,
        };
        self
    }

    /// `date` in full, as it is read out: `15 December 2026`.
    pub fn long_date(&self, date: Date) -> String {
        write_pattern(&self.names.long_date, date, &self.names)
    }

    /// `date`'s month and year: `December 2026`.
    pub fn month_and_year(&self, date: Date) -> String {
        write_pattern(&self.names.month_year, date, &self.names)
    }

    /// `time` as the locale's clock shows it: `14:30`, `2:30 PM`.
    pub fn short_time(&self, time: Time, seconds: bool) -> String {
        let mut text = match self.hour_cycle {
            HourCycle::H24 => format!("{:02}:{:02}", time.hour, time.minute),
            HourCycle::H12 => format!("{}:{:02}", hour12(time.hour), time.minute),
        };
        if seconds {
            text.push_str(&format!(":{:02}", time.second));
        }
        if self.hour_cycle == HourCycle::H12 {
            text.push(' ');
            text.push_str(&self.names.day_periods[usize::from(time.hour >= 12)]);
        }
        text
    }

    /// `at` in full, with its date, its time or both.
    pub(super) fn describe(&self, at: DateTime, date: bool, time: bool, seconds: bool) -> String {
        match (date, time) {
            (true, false) => self.long_date(at.date),
            (false, _) => self.short_time(at.time, seconds),
            (true, true) => format!(
                "{}, {}",
                self.long_date(at.date),
                self.short_time(at.time, seconds)
            ),
        }
    }
}

/// `hour` (0 to 23) on a 12-hour clock: 1 to 12.
pub(super) fn hour12(hour: u8) -> u8 {
    match hour % 12 {
        0 => 12,
        h => h,
    }
}

/// The first day on or before `date` that starts a week.
pub(super) fn week_start(date: Date, first: Weekday) -> Date {
    let back = (date.weekday() as i64 - first as i64).rem_euclid(7);
    date.add_days(-back).unwrap_or(date)
}

/// How a locale orders the parts of a date.
pub(super) fn order(order: DateOrder) -> [super::model::Part; 3] {
    use super::model::Part::{Day, Month, Year};
    match order {
        DateOrder::YearMonthDay => [Year, Month, Day],
        DateOrder::DayMonthYear => [Day, Month, Year],
        DateOrder::MonthDayYear => [Month, Day, Year],
    }
}

/// The digit a typed character stands for, in the scripts whose digits
/// keyboards type: Latin, Arabic, Persian, Devanagari, Bengali, Thai and
/// full-width.
pub(super) fn digit(c: char) -> Option<u32> {
    const ZEROS: [u32; 7] = [0x30, 0x660, 0x6F0, 0x966, 0x9E6, 0xE50, 0xFF10];
    let c = c as u32;
    ZEROS
        .iter()
        .find(|zero| (**zero..**zero + 10).contains(&c))
        .map(|zero| c - zero)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(s: &str) -> Date {
        s.parse().unwrap()
    }

    #[test]
    fn patterns_write_a_date_as_the_locale_does() {
        let mut l = CalendarLocale::default();
        let day = date("2026-12-05");
        assert_eq!(l.long_date(day), "5 December 2026");
        assert_eq!(l.month_and_year(day), "December 2026");
        l.names.long_date = "MMMM d, y".into();
        assert_eq!(l.long_date(day), "December 5, 2026");
        l.names.long_date = "d 'de' MMMM 'de' y".into();
        assert_eq!(l.long_date(day), "5 de December de 2026");
        l.names.long_date = "y年M月d日".into();
        assert_eq!(l.long_date(day), "2026年12月5日");
        l.names.long_date = "dd.MM.y 'o''clock' ''".into();
        assert_eq!(l.long_date(day), "05.12.2026 oclock '");
        l.names.long_date = "EEEE d MMMM y G".into();
        assert_eq!(l.long_date(day), "5 December 2026", "unknown letters go");
        l.names.months[11] = "декабря".into();
        l.names.standalone_months[11] = "декабрь".into();
        l.names.long_date = "d MMMM y".into();
        assert_eq!(l.long_date(day), "5 декабря 2026");
        assert_eq!(l.month_and_year(day), "декабрь 2026");
    }

    #[test]
    fn a_platforms_patterns_give_the_order_the_separator_and_the_clock() {
        use DateOrder::*;
        for (pattern, order, separator) in [
            ("dd.MM.yy", DayMonthYear, '.'),
            ("M/d/yy", MonthDayYear, '/'),
            ("d\u{200f}/M\u{200f}/y", DayMonthYear, '/'),
            ("y. MM. dd.", YearMonthDay, '.'),
            ("yyyy-MM-dd", YearMonthDay, '-'),
            ("y年M月d日", YearMonthDay, '/'),
            ("dd MMM, yyyy", DayMonthYear, '/'),
            ("d 'de-y' M y", DayMonthYear, '/'),
        ] {
            let l = CalendarLocale::default().with_short_date(pattern);
            assert_eq!(
                (l.date_order, l.date_separator),
                (order, separator),
                "{pattern}"
            );
        }
        let kept = CalendarLocale::default().with_short_date("MMMM y");
        assert_eq!(kept, CalendarLocale::default());
        for (pattern, cycle) in [
            ("HH 'Uhr'", HourCycle::H24),
            ("HH 'h'", HourCycle::H24),
            ("h:mm a", HourCycle::H12),
            ("Bh時", HourCycle::H12),
        ] {
            let l = CalendarLocale::default().with_time(pattern);
            assert_eq!(l.hour_cycle, cycle, "{pattern}");
        }
    }

    #[test]
    fn times_follow_the_hour_cycle() {
        let mut l = CalendarLocale::default();
        let t = |s: &str| s.parse::<Time>().unwrap();
        assert_eq!(l.short_time(t("09:05"), false), "09:05");
        assert_eq!(l.short_time(t("09:05:07"), true), "09:05:07");
        l.hour_cycle = HourCycle::H12;
        for (at, text) in [
            ("00:00", "12:00 AM"),
            ("09:05", "9:05 AM"),
            ("12:00", "12:00 PM"),
            ("23:59", "11:59 PM"),
        ] {
            assert_eq!(l.short_time(t(at), false), text);
        }
    }

    #[test]
    fn words_come_by_language_with_english_for_the_rest() {
        let day = |l: &str| CalendarWords::for_language(l).day;
        assert_eq!(day("en-GB"), "Day");
        assert_eq!(day("de_DE"), "Tag");
        assert_eq!(day("pt-BR"), "Dia");
        assert_eq!(day("eo"), "Day");
        assert_eq!(day(""), "Day");
        assert_eq!(CalendarWords::for_language("zh-TW").week, "週");
        assert_eq!(CalendarWords::for_language("zh-Hant-HK").week, "週");
        assert_eq!(CalendarWords::for_language("zh-CN").week, "周");
        for (language, row) in LANGUAGES {
            assert!(row.iter().all(|w| !w.is_empty()), "{language}");
        }
    }

    #[test]
    fn a_week_starts_on_the_locales_first_day() {
        let day = date("2026-12-01"); // a Tuesday
        for (first, start) in [
            (Weekday::Monday, "2026-11-30"),
            (Weekday::Sunday, "2026-11-29"),
            (Weekday::Saturday, "2026-11-28"),
            (Weekday::Tuesday, "2026-12-01"),
        ] {
            assert_eq!(week_start(day, first), date(start), "{first:?}");
        }
    }

    #[test]
    fn digits_of_other_scripts_are_digits() {
        assert_eq!(digit('7'), Some(7));
        assert_eq!(digit('٣'), Some(3));
        assert_eq!(digit('۹'), Some(9));
        assert_eq!(digit('５'), Some(5));
        assert_eq!(digit('a'), None);
        assert_eq!(digit('/'), None);
        assert_eq!(digit(':'), None);
    }
}

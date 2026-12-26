//! What a locale calls the parts of a date: the month and day names the
//! system gives, the picker's own words, and the patterns a full date and
//! a month are written in.

use super::model::Part;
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
    /// Names the date beside a time, or beside the button that empties it.
    date,
    /// Names the time beside a calendar.
    time,
}

/// How many words a language has.
const WORDS: usize = 17;

/// The words, by language. A row is in [`CalendarWords`]' order.
#[rustfmt::skip]
const LANGUAGES: &[(&str, [&str; WORDS])] = &[
    ("en", ["Day", "Month", "Year", "Hour", "Minute", "Second", "AM or PM", "Previous month", "Next month", "Open calendar", "Today", "Unavailable", "Clear date", "No date", "Week", "Date", "Time"]),
    ("de", ["Tag", "Monat", "Jahr", "Stunde", "Minute", "Sekunde", "Tageshälfte", "Vorheriger Monat", "Nächster Monat", "Kalender öffnen", "Heute", "Nicht verfügbar", "Datum löschen", "Kein Datum", "Woche", "Datum", "Uhrzeit"]),
    ("fr", ["Jour", "Mois", "Année", "Heure", "Minute", "Seconde", "Matin ou après-midi", "Mois précédent", "Mois suivant", "Ouvrir le calendrier", "Aujourd’hui", "Indisponible", "Effacer la date", "Aucune date", "Semaine", "Date", "Heure"]),
    ("es", ["Día", "Mes", "Año", "Hora", "Minuto", "Segundo", "a. m. o p. m.", "Mes anterior", "Mes siguiente", "Abrir calendario", "Hoy", "No disponible", "Borrar fecha", "Sin fecha", "Semana", "Fecha", "Hora"]),
    ("it", ["Giorno", "Mese", "Anno", "Ora", "Minuto", "Secondo", "AM o PM", "Mese precedente", "Mese successivo", "Apri calendario", "Oggi", "Non disponibile", "Cancella data", "Nessuna data", "Settimana", "Data", "Ora"]),
    ("pt", ["Dia", "Mês", "Ano", "Hora", "Minuto", "Segundo", "AM ou PM", "Mês anterior", "Próximo mês", "Abrir calendário", "Hoje", "Indisponível", "Limpar data", "Sem data", "Semana", "Data", "Hora"]),
    ("nl", ["Dag", "Maand", "Jaar", "Uur", "Minuut", "Seconde", "AM of PM", "Vorige maand", "Volgende maand", "Kalender openen", "Vandaag", "Niet beschikbaar", "Datum wissen", "Geen datum", "Week", "Datum", "Tijd"]),
    ("sv", ["Dag", "Månad", "År", "Timme", "Minut", "Sekund", "FM eller EM", "Föregående månad", "Nästa månad", "Öppna kalender", "I dag", "Inte tillgänglig", "Rensa datum", "Inget datum", "Vecka", "Datum", "Tid"]),
    ("pl", ["Dzień", "Miesiąc", "Rok", "Godzina", "Minuta", "Sekunda", "AM lub PM", "Poprzedni miesiąc", "Następny miesiąc", "Otwórz kalendarz", "Dzisiaj", "Niedostępny", "Wyczyść datę", "Brak daty", "Tydzień", "Data", "Godzina"]),
    ("ru", ["День", "Месяц", "Год", "Час", "Минута", "Секунда", "AM или PM", "Предыдущий месяц", "Следующий месяц", "Открыть календарь", "Сегодня", "Недоступно", "Очистить дату", "Нет даты", "Неделя", "Дата", "Время"]),
    ("tr", ["Gün", "Ay", "Yıl", "Saat", "Dakika", "Saniye", "ÖÖ veya ÖS", "Önceki ay", "Sonraki ay", "Takvimi aç", "Bugün", "Kullanılamıyor", "Tarihi temizle", "Tarih yok", "Hafta", "Tarih", "Saat"]),
    ("ar", ["اليوم", "الشهر", "السنة", "الساعة", "الدقيقة", "الثانية", "ص أو م", "الشهر السابق", "الشهر التالي", "فتح التقويم", "اليوم الحالي", "غير متاح", "مسح التاريخ", "بلا تاريخ", "الأسبوع", "التاريخ", "الوقت"]),
    ("ja", ["日", "月", "年", "時", "分", "秒", "午前または午後", "前の月", "次の月", "カレンダーを開く", "今日", "選択できません", "日付を消去", "日付なし", "週", "日付", "時刻"]),
    ("ko", ["일", "월", "연도", "시", "분", "초", "오전 또는 오후", "이전 달", "다음 달", "캘린더 열기", "오늘", "선택할 수 없음", "날짜 지우기", "날짜 없음", "주", "날짜", "시간"]),
    ("zh", ["日", "月", "年", "时", "分", "秒", "上午或下午", "上个月", "下个月", "打开日历", "今天", "不可用", "清除日期", "无日期", "周", "日期", "时间"]),
    ("zh-hant", ["日", "月", "年", "時", "分", "秒", "上午或下午", "上個月", "下個月", "打開行事曆", "今天", "無法使用", "清除日期", "無日期", "週", "日期", "時間"]),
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

/// What a pattern is made of.
#[derive(Clone, PartialEq, Eq, Debug)]
enum Token {
    /// A letter and how often it stands there: `yyyy`.
    Letters(char, usize),
    /// The text between them, without its quotes.
    Text(String),
}

/// `pattern`'s tokens; `None` for one whose quote does not end, which
/// cannot be read.
fn tokens(pattern: &str) -> Option<Vec<Token>> {
    let mut out = Vec::new();
    let mut text = String::new();
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\'' {
            // `''` is a quote, outside quotes and in them; `'text'` is text.
            if chars.next_if_eq(&'\'').is_some() {
                text.push('\'');
                continue;
            }
            loop {
                match chars.next()? {
                    '\'' if chars.next_if_eq(&'\'').is_some() => text.push('\''),
                    '\'' => break,
                    c => text.push(c),
                }
            }
            continue;
        }
        if !c.is_ascii_alphabetic() {
            text.push(c);
            continue;
        }
        if !text.is_empty() {
            out.push(Token::Text(std::mem::take(&mut text)));
        }
        let mut run = 1;
        while chars.next_if_eq(&c).is_some() {
            run += 1;
        }
        out.push(Token::Letters(c, run));
    }
    if !text.is_empty() {
        out.push(Token::Text(text));
    }
    Some(out)
}

/// `pattern`'s letters replaced by the parts of `date` (see
/// [`CalendarNames::long_date`]). A letter it does not know is dropped.
fn write_pattern(pattern: &str, date: Date, names: &CalendarNames) -> String {
    let month = usize::from(date.month.clamp(1, 12)) - 1;
    let mut out = String::new();
    for token in tokens(pattern).unwrap_or_default() {
        let (c, run) = match token {
            Token::Text(text) => {
                out.push_str(&text);
                continue;
            }
            Token::Letters(c, run) => (c, run),
        };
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

/// What a date or a time in numbers is made of, in order.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) enum Written {
    Part(Part),
    /// What stands between two parts, before the first or after the last.
    Text(String),
}

/// A date's or a time's pattern, and the field of the locale it goes with.
#[derive(Clone, PartialEq, Eq, Debug)]
struct Pattern<T> {
    with: T,
    pieces: Vec<Written>,
}

/// The patterns a platform gave a locale, as far as they could be read.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Patterns {
    date: Option<Pattern<char>>,
    time: Option<Pattern<HourCycle>>,
    /// The time with its seconds.
    seconds: Option<Pattern<HourCycle>>,
}

/// `pattern`'s pieces, where `part` says which part a letter is. `None`
/// for one with another letter, or with a part twice.
fn numeric(pattern: &str, part: fn(char, usize) -> Option<Part>) -> Option<Vec<Written>> {
    let mut pieces = Vec::new();
    for token in tokens(pattern)? {
        let piece = match token {
            Token::Letters(c, run) => Written::Part(part(c, run)?),
            Token::Text(text) => {
                // The marks that turn a line of text around do nothing to
                // segments, and a thin space is a space.
                let text = text
                    .chars()
                    .filter(|c| !matches!(c, '\u{200e}' | '\u{200f}' | '\u{61c}'))
                    .map(|c| if c.is_whitespace() { ' ' } else { c })
                    .collect::<String>();
                if text.is_empty() {
                    continue;
                }
                Written::Text(text)
            }
        };
        if matches!(piece, Written::Part(_)) && pieces.contains(&piece) {
            return None;
        }
        pieces.push(piece);
    }
    Some(pieces)
}

/// The parts among `pieces`, in order.
pub(super) fn parts(pieces: &[Written]) -> Vec<Part> {
    let part = |piece: &Written| match piece {
        Written::Part(part) => Some(*part),
        Written::Text(_) => None,
    };
    pieces.iter().filter_map(part).collect()
}

fn text(text: &str) -> Written {
    Written::Text(text.to_owned())
}

/// `pieces` of a time without its seconds: what sets them off goes too.
fn without_seconds(mut pieces: Vec<Written>) -> Vec<Written> {
    let Some(at) = pieces
        .iter()
        .position(|p| *p == Written::Part(Part::Second))
    else {
        return pieces;
    };
    let is_text = |p: Option<&Written>| matches!(p, Some(Written::Text(_)));
    let before = at > 0 && is_text(pieces.get(at - 1));
    let after = is_text(pieces.get(at + 1));
    match () {
        // A unit of their own: `mm 'min' ss 's'`.
        _ if after && !(before && pieces[at - 1] == between_time(&pieces)) => {
            pieces.drain(at..=at + 1)
        }
        _ if before => pieces.drain(at - 1..=at),
        _ => pieces.drain(at..=at),
    };
    pieces
}

/// `pieces` of a time with its seconds after its minutes, set off as the
/// minutes are.
fn with_seconds(mut pieces: Vec<Written>) -> Vec<Written> {
    let minute = pieces
        .iter()
        .position(|p| *p == Written::Part(Part::Minute));
    let Some(minute) = minute else {
        return pieces;
    };
    let between = between_time(&pieces);
    let units = matches!(&between, Written::Text(t) if t.contains(char::is_alphabetic));
    if units && matches!(pieces.get(minute + 1), Some(Written::Text(_))) {
        // `HH時mm分`: after the minutes' unit.
        pieces.insert(minute + 2, Written::Part(Part::Second));
    } else {
        pieces.splice(
            minute + 1..minute + 1,
            [between, Written::Part(Part::Second)],
        );
    }
    pieces
}

/// What stands before a time's minutes.
fn between_time(pieces: &[Written]) -> Written {
    pieces
        .windows(2)
        .find(|w| w[1] == Written::Part(Part::Minute))
        .map(|w| w[0].clone())
        .filter(|w| matches!(w, Written::Text(_)))
        .unwrap_or_else(|| text(":"))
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
    /// Unicode's date letters (`dd.MM.y`, `yyyy/dd/MM`, `y年M月d日`): the
    /// field shows the parts in its order with its text between them, each
    /// part in as many digits as it can have. Sets
    /// [`date_order`](CalendarLocale::date_order) and
    /// [`date_separator`](CalendarLocale::date_separator) too, and is used
    /// until one of them is set to something else. For a backend, whose
    /// platform gives a pattern.
    ///
    /// One that names the month (`d MMM y`) gives its order and its
    /// separator, or `/`: a field has the month's number. One without
    /// exactly a day, a month and a year, or with another letter, changes
    /// nothing: give the locale's own first, then the user's.
    pub fn with_short_date(mut self, pattern: &str) -> Self {
        let part = |c, run| match (c, run) {
            ('d', 1 | 2) => Some(Part::Day),
            ('M' | 'L', _) => Some(Part::Month),
            ('y' | 'u', _) => Some(Part::Year),
            _ => None,
        };
        let Some(pieces) = numeric(pattern, part) else {
            return self;
        };
        let Ok(parts) = <[Part; 3]>::try_from(parts(&pieces)) else {
            return self;
        };
        let orders = [
            DateOrder::YearMonthDay,
            DateOrder::DayMonthYear,
            DateOrder::MonthDayYear,
            DateOrder::YearDayMonth,
            DateOrder::DayYearMonth,
            DateOrder::MonthYearDay,
        ];
        let Some(found) = orders.into_iter().find(|o| order(*o) == parts) else {
            return self;
        };
        self.date_order = found;
        // Not one in quotes, which is a word's.
        self.date_separator = pattern
            .split('\'')
            .step_by(2)
            .flat_map(str::chars)
            .find(|c| matches!(c, '/' | '.' | '-'))
            .unwrap_or('/');
        let named = tokens(pattern)
            .unwrap_or_default()
            .iter()
            .any(|t| matches!(t, Token::Letters('M' | 'L', 3..)));
        self.patterns.date = (!named).then_some(Pattern {
            with: self.date_separator,
            pieces,
        });
        self
    }

    /// This locale with its times written as `pattern`, in Unicode's time
    /// letters (`HH:mm`, `h:mm a`, `a h.mm`): the field shows the parts, and
    /// AM or PM, in its order with its text between them. Sets
    /// [`hour_cycle`](CalendarLocale::hour_cycle) too, and is used until
    /// that is set to something else. For a backend, as
    /// [`with_short_date`](CalendarLocale::with_short_date).
    ///
    /// One with the hour alone (`HH 'Uhr'`) says which clock it is. One that
    /// cannot be read, or has a 12-hour clock and no place for AM and PM,
    /// changes nothing.
    pub fn with_time(mut self, pattern: &str) -> Self {
        if let Some((cycle, pieces)) = time_pattern(pattern) {
            self.hour_cycle = cycle;
            // One without its minutes says the clock, and leaves how a
            // time is written as it was.
            if parts(&pieces).contains(&Part::Minute) {
                self.patterns.time = Some(Pattern {
                    with: cycle,
                    pieces,
                });
            }
        }
        self
    }

    /// How this locale writes a time with its seconds (`HH:mm:ss`), where
    /// that is not [`with_time`](CalendarLocale::with_time)'s with the
    /// seconds after the minutes. Used while its clock is the locale's.
    pub fn with_time_and_seconds(mut self, pattern: &str) -> Self {
        if let Some((with, pieces)) = time_pattern(pattern) {
            let parts = parts(&pieces);
            if parts.contains(&Part::Minute) && parts.contains(&Part::Second) {
                self.patterns.seconds = Some(Pattern { with, pieces });
            }
        }
        self
    }

    /// A numeric date's parts and what stands between them.
    pub(super) fn date_pieces(&self) -> Vec<Written> {
        let [a, b, c] = order(self.date_order);
        if let Some(pattern) = &self.patterns.date {
            if pattern.with == self.date_separator && parts(&pattern.pieces) == [a, b, c] {
                return pattern.pieces.clone();
            }
        }
        let between = text(&self.date_separator.to_string());
        let [a, b, c] = [a, b, c].map(Written::Part);
        vec![a, between.clone(), b, between, c]
    }

    /// Whether `c` stands between the parts of a date or a time.
    pub(super) fn separates(&self, c: char) -> bool {
        let pieces = [self.date_pieces(), self.time_pieces(true)];
        !c.is_whitespace()
            && pieces
                .iter()
                .flatten()
                .any(|piece| matches!(piece, Written::Text(text) if text.contains(c)))
    }

    /// A time's parts, with its `seconds` or without, and what stands
    /// between them.
    pub(super) fn time_pieces(&self, seconds: bool) -> Vec<Written> {
        let given = |pattern: &Option<Pattern<HourCycle>>| {
            let pattern = pattern.as_ref().filter(|p| p.with == self.hour_cycle);
            pattern.map(|p| p.pieces.clone())
        };
        if let Some(whole) = given(&self.patterns.seconds).filter(|_| seconds) {
            return whole;
        }
        let short = given(&self.patterns.time).unwrap_or_else(|| {
            let mut pieces = vec![
                Written::Part(Part::Hour),
                text(":"),
                Written::Part(Part::Minute),
            ];
            if self.hour_cycle == HourCycle::H12 {
                pieces.extend([text(" "), Written::Part(Part::Period)]);
            }
            pieces
        });
        match (seconds, parts(&short).contains(&Part::Second)) {
            (true, false) => with_seconds(short),
            (false, true) => without_seconds(short),
            _ => short,
        }
    }

    /// `date` in full, as it is read out: `15 December 2026`.
    pub fn long_date(&self, date: Date) -> String {
        write_pattern(&self.names.long_date, date, &self.names)
    }

    /// `date`'s month and year: `December 2026`.
    pub fn month_and_year(&self, date: Date) -> String {
        write_pattern(&self.names.month_year, date, &self.names)
    }

    /// `time` as the locale writes it: `14:30`, `2:30 PM`.
    pub fn short_time(&self, time: Time, seconds: bool) -> String {
        let mut out = String::new();
        for piece in self.time_pieces(seconds) {
            match piece {
                Written::Text(text) => out.push_str(&text),
                Written::Part(Part::Hour) if self.hour_cycle == HourCycle::H12 => {
                    out.push_str(&hour12(time.hour).to_string());
                }
                Written::Part(Part::Period) => {
                    out.push_str(&self.names.day_periods[usize::from(time.hour >= 12)]);
                }
                Written::Part(part) => {
                    let number = match part {
                        Part::Hour => time.hour,
                        Part::Minute => time.minute,
                        _ => time.second,
                    };
                    out.push_str(&format!("{number:02}"));
                }
            }
        }
        out.trim().to_owned()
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

/// The clock and the pieces of a time's pattern, if it can be read.
fn time_pattern(pattern: &str) -> Option<(HourCycle, Vec<Written>)> {
    let part = |c, run| match (c, run) {
        ('h' | 'K' | 'H' | 'k', 1 | 2) => Some(Part::Hour),
        ('m', 1 | 2) => Some(Part::Minute),
        ('s', 1 | 2) => Some(Part::Second),
        ('a' | 'b' | 'B', _) => Some(Part::Period),
        _ => None,
    };
    let pieces = numeric(pattern, part)?;
    let twelve = tokens(pattern)
        .unwrap_or_default()
        .iter()
        .any(|t| matches!(t, Token::Letters('h' | 'K', _)));
    let parts = parts(&pieces);
    let has = |part| parts.contains(&part);
    if !has(Part::Hour) || (twelve && has(Part::Minute) && !has(Part::Period)) {
        return None;
    }
    let cycle = match twelve {
        true => HourCycle::H12,
        false => HourCycle::H24,
    };
    Some((cycle, pieces))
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
pub(super) fn order(order: DateOrder) -> [Part; 3] {
    use Part::{Day, Month, Year};
    match order {
        DateOrder::YearMonthDay => [Year, Month, Day],
        DateOrder::DayMonthYear => [Day, Month, Year],
        DateOrder::MonthDayYear => [Month, Day, Year],
        DateOrder::YearDayMonth => [Year, Day, Month],
        DateOrder::DayYearMonth => [Day, Year, Month],
        DateOrder::MonthYearDay => [Month, Year, Day],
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
        assert_eq!(l.long_date(day), "05.12.2026 o'clock '");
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

    /// A field's pieces, `|` around the text.
    fn pieces(of: Vec<Written>) -> String {
        let letter = |part| match part {
            Part::Year => "y",
            Part::Month => "M",
            Part::Day => "d",
            Part::Hour => "H",
            Part::Minute => "m",
            Part::Second => "s",
            Part::Period => "a",
        };
        of.into_iter()
            .map(|piece| match piece {
                Written::Part(part) => letter(part).to_owned(),
                Written::Text(text) => format!("|{text}|"),
            })
            .collect()
    }

    #[test]
    fn a_date_is_written_as_its_whole_pattern() {
        let own = CalendarLocale::default().with_short_date("dd.MM.y");
        for (pattern, written) in [
            ("yyyy/dd/MM", "y|/|d|/|M"),
            ("dd/yyyy/MM", "d|/|y|/|M"),
            ("MM-yyyy-dd", "M|-|y|-|d"),
            ("yyyy. MM. dd.", "y|. |M|. |d|.|"),
            ("y年M月d日", "y|年|M|月|d|日|"),
            ("d\u{200f}/M\u{200f}/y", "d|/|M|/|y"),
            ("d 'de' M 'de' y", "d| de |M| de |y"),
            ("dd\u{a0}MM\u{a0}y", "d| |M| |y"),
            // The month by name: its order alone.
            ("MMM dd, yyyy", "M|/|d|/|y"),
            // Not to be read: the locale's own.
            ("yyyy/MM", "d|.|M|.|y"),
            ("dd/MM/yyyy dd", "d|.|M|.|y"),
            ("EEE dd/MM/yyyy", "d|.|M|.|y"),
            ("dd/MM/yy G", "d|.|M|.|y"),
            ("DDD yyyy", "d|.|M|.|y"),
            ("", "d|.|M|.|y"),
        ] {
            let l = own.clone().with_short_date(pattern);
            assert_eq!(pieces(l.date_pieces()), written, "{pattern}");
        }
        // What an app sets is what it gets.
        let mut l = own;
        l.date_separator = '-';
        assert_eq!(pieces(l.date_pieces()), "d|-|M|-|y");
        l.date_order = DateOrder::MonthYearDay;
        assert_eq!(pieces(l.date_pieces()), "M|-|y|-|d");
    }

    #[test]
    fn a_time_is_written_as_its_whole_pattern() {
        let own = CalendarLocale::default().with_time("HH.mm");
        for (pattern, written, with_seconds, spoken) in [
            ("a h.mm", "a| |H|.|m", "a| |H|.|m|.|s", "PM 2.05"),
            ("h:mm\u{202f}a", "H|:|m| |a", "H|:|m|:|s| |a", "2:05 PM"),
            ("ah:mm", "aH|:|m", "aH|:|m|:|s", "PM2:05"),
            ("HH 'h' mm", "H| h |m", "H| h |m| h |s", "14 h 05"),
            ("H時mm分", "H|時|m|分|", "H|時|m|分|s", "14時05分"),
            ("HH:mm:ss", "H|:|m", "H|:|m|:|s", "14:05"),
            (
                "HH 'h' mm 'min' ss 's'",
                "H| h |m| min |",
                "H| h |m| min |s| s|",
                "14 h 05 min",
            ),
            ("HH:mm 'Uhr'", "H|:|m| Uhr|", "H|:|m|:|s| Uhr|", "14:05 Uhr"),
            ("HH:mm a", "H|:|m| |a", "H|:|m|:|s| |a", "14:05 PM"),
            // Not to be read, or half the day could not be set.
            ("h:mm", "H|.|m", "H|.|m|.|s", "14.05"),
            ("mm:ss", "H|.|m", "H|.|m|.|s", "14.05"),
            ("HH:mm z", "H|.|m", "H|.|m|.|s", "14.05"),
            ("HH:mm HH", "H|.|m", "H|.|m|.|s", "14.05"),
        ] {
            let l = own.clone().with_time(pattern);
            assert_eq!(pieces(l.time_pieces(false)), written, "{pattern}");
            assert_eq!(pieces(l.time_pieces(true)), with_seconds, "{pattern}");
            let time = Time::new(14, 5, 9).unwrap();
            assert_eq!(l.short_time(time, false), spoken, "{pattern}");
        }
        let l = own.clone().with_time_and_seconds("HH 'h' mm:ss");
        assert_eq!(pieces(l.time_pieces(false)), "H|.|m");
        assert_eq!(pieces(l.time_pieces(true)), "H| h |m|:|s");
        // An app's own clock.
        let mut l = own.with_time("a h.mm").with_time_and_seconds("a h.mm.ss");
        l.hour_cycle = HourCycle::H24;
        assert_eq!(pieces(l.time_pieces(true)), "H|:|m|:|s");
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

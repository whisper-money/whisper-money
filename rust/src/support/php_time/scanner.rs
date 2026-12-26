//! A port of timelib's scanner (`parse_date.re`, 2022.16; PHP 8.5 bundles 2022.17): how
//! `strtotime`, `date_parse` and `new DateTime()` read a string into date, time, zone and relative
//! parts. Each rule is the re2c pattern, matched the way re2c matches: the longest match at the
//! cursor wins, the earlier rule on a tie. Each action is the C one, helper for helper.

use std::sync::LazyLock;

use laravel::time::tz::TimeZone;
use regex_automata::hybrid::dfa::{Cache, DFA, OverlappingState};
use regex_automata::util::syntax;
use regex_automata::{Anchored, Input, MatchKind};

use super::zones::ABBREVIATIONS;

/// `TIMELIB_UNSET`: a field the string didn't give.
pub const UNSET: i64 = -9_999_999;

/// `TIMELIB_SPECIAL_WEEKDAY`, `…_DAY_OF_WEEK_IN_MONTH`, `…_LAST_DAY_OF_WEEK_IN_MONTH`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Special {
    #[default]
    None,
    Weekday,
    DayOfWeekInMonth,
    LastDayOfWeekInMonth,
}

/// `first day of` and `last day of`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FirstLast {
    #[default]
    None,
    First,
    Last,
}

/// `timelib_rel_time`, as far as the parser fills it.
#[derive(Debug, Clone, Default)]
pub struct Relative {
    pub y: i64,
    pub m: i64,
    pub d: i64,
    pub h: i64,
    pub i: i64,
    pub s: i64,
    pub us: i64,
    pub weekday: i64,
    pub weekday_behavior: i64,
    pub have_weekday_relative: bool,
    pub have_special_relative: bool,
    pub special: Special,
    pub special_amount: i64,
    pub first_last_day_of: FirstLast,
}

/// The zone the string names.
#[derive(Debug, Clone, Default)]
pub enum Zone {
    #[default]
    None,
    /// `+02:00`, `GMT-5`, `@…`: `z` seconds east of UTC.
    Offset,
    /// `CEST`: `z` plus `dst` hours.
    Abbreviation,
    /// `Europe/Madrid`.
    Identifier(TimeZone),
}

/// `timelib_time` as the scanner leaves it, with its error and warning counts.
#[derive(Debug, Clone)]
pub struct Parsed {
    pub y: i64,
    pub m: i64,
    pub d: i64,
    pub h: i64,
    pub i: i64,
    pub s: i64,
    pub us: i64,
    pub z: i64,
    pub dst: i64,
    pub zone: Zone,
    pub have_time: i64,
    pub have_date: bool,
    pub have_zone: i64,
    pub have_relative: bool,
    pub relative: Relative,
    pub errors: usize,
    pub warnings: usize,
}

impl Parsed {
    fn unset() -> Self {
        Self {
            y: UNSET,
            m: UNSET,
            d: UNSET,
            h: UNSET,
            i: UNSET,
            s: UNSET,
            us: UNSET,
            z: UNSET,
            dst: UNSET,
            zone: Zone::None,
            have_time: 0,
            have_date: false,
            have_zone: 0,
            have_relative: false,
            relative: Relative::default(),
            errors: 0,
            warnings: 0,
        }
    }
}

/// `timelib_strtotime()`.
pub fn parse(text: &[u8]) -> Parsed {
    let mut time = Parsed::unset();
    let trimmed = trim(text);
    if trimmed.iter().all(|byte| is_space(*byte)) {
        time.errors += 1;
        return time;
    }

    let length = trimmed.len();
    let mut buffer = trimmed.to_vec();
    buffer.extend([0; 8]);
    let mut cache = Cache::new(&SCANNER.dfa);
    let mut cursor = 0;
    while cursor <= length {
        let (rule, end) = longest_match(&mut cache, &buffer, cursor);
        let token = c_str(&buffer[cursor..end]);
        cursor = end;
        act(rule, token, &mut time);
    }

    if time.have_time != 0 && !valid_time(time.h, time.i, time.s) {
        time.warnings += 1;
    }
    if time.have_date && !valid_date(time.y, time.m, time.d) {
        time.warnings += 1;
    }

    time
}

/// C's `isspace`.
fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// `timelib_strtotime`'s trim: leading spaces while one character is left, then trailing ones.
fn trim(text: &[u8]) -> &[u8] {
    if text.is_empty() {
        return text;
    }
    let (mut start, mut end) = (0, text.len() - 1);
    while is_space(text[start]) && start < end {
        start += 1;
    }
    while is_space(text[end]) && end > start {
        end -= 1;
    }

    &text[start..=end]
}

/// The token as C sees it: up to its first NUL.
fn c_str(token: &[u8]) -> &[u8] {
    token
        .iter()
        .position(|byte| *byte == 0)
        .map_or(token, |end| &token[..end])
}

fn valid_time(h: i64, i: i64, s: i64) -> bool {
    (0..=23).contains(&h) && (0..=59).contains(&i) && (0..=59).contains(&s)
}

/// `timelib_valid_date`.
pub fn valid_date(y: i64, m: i64, d: i64) -> bool {
    (1..=12).contains(&m) && d >= 1 && d <= days_in_month(y, m)
}

pub fn is_leap(y: i64) -> bool {
    y % 4 == 0 && (y % 100 != 0 || y % 400 == 0)
}

pub fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        2 if is_leap(y) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rule {
    Yesterday,
    Now,
    Noon,
    MidnightToday,
    Tomorrow,
    Timestamp,
    TimestampMs,
    FirstLastDayOf,
    BackFrontOf,
    WeekdayOf,
    Time12,
    MssqlTime,
    Time24,
    GnuNoColon,
    Iso8601NoColon,
    American,
    Iso8601Date4,
    Iso8601Date2,
    Iso8601DateX,
    GnuDateShorter,
    GnuDateShort,
    DateFull,
    PointedDate4,
    PointedDate2,
    DateNoDay,
    DateNoDayRev,
    DateTextual,
    DateNoYearRev,
    DateNoColon,
    XmlRpc,
    PgYdotd,
    IsoWeekday,
    IsoWeek,
    PgTextShort,
    PgTextReverse,
    Clf,
    Year4,
    Ago,
    DayText,
    RelativeTextWeek,
    RelativeText,
    MonthText,
    Timezone,
    DateShortWithTime12,
    DateShortWithTime,
    RelativeNumber,
    Separator,
    Space,
    Newline,
    Any,
}

/// The re2c rules in file order, each with its pattern.
fn rules() -> Vec<(Rule, String)> {
    let space = r"(?:[ \t]+|(?:\xC2\xA0)+|(?:\xE2\x80\xAF)+)";
    let frac = r"\.[0-9]+";
    let hour24 = "(?:[01]?[0-9]|2[0-4])";
    let hour24lz = "(?:[01][0-9]|2[0-4])";
    let hour12 = "(?:0?[1-9]|1[0-2])";
    let minute = "(?:[0-5]?[0-9])";
    let minutelz = "(?:[0-5][0-9])";
    let second = format!("(?:{minute}|60)");
    let secondlz = format!("(?:{minutelz}|60)");
    let meridian = r"(?:[AaPp]\.?[Mm]\.?)[\x00\t ]";
    let tz = r"(?:\(?[A-Za-z]{1,6}\)?|[A-Z][a-z]+(?:[_/-][A-Za-z]+)+)";
    let tzcorrection = format!(
        "(?:GMT)?[+-](?:{hour24}(?::?{minute})?|{hour24lz}{minutelz}{secondlz}|{hour24lz}:{minutelz}:{secondlz})"
    );
    let month = "(?:0?[0-9]|1[0-2])";
    let day = "(?:(?:[0-2]?[0-9]|3[01])(?:st|nd|rd|th)?)";
    let year = "[0-9]{1,4}";
    let year2 = "[0-9]{2}";
    let year4 = "[0-9]{4}";
    let dayofyear = "(?:00[1-9]|0[1-9][0-9]|[12][0-9][0-9]|3[0-5][0-9]|36[0-6])";
    let weekofyear = "(?:0[1-9]|[1-4][0-9]|5[0-3])";
    let monthlz = "(?:0[0-9]|1[0-2])";
    let daylz = "(?:0[0-9]|[12][0-9]|3[01])";
    let dayfulls = "(?i:sundays|mondays|tuesdays|wednesdays|thursdays|fridays|saturdays)";
    let dayfull = "(?i:sunday|monday|tuesday|wednesday|thursday|friday|saturday)";
    let dayabbr = "(?i:sun|mon|tue|wed|thu|fri|sat)";
    let daytext = format!("(?:{dayfulls}|{dayfull}|{dayabbr}|(?i:weekdays?))");
    let monthfull = "(?i:january|february|march|april|may|june|july|august|september|october|november|december)";
    let monthabbr = "(?i:jan|feb|mar|apr|may|jun|jul|aug|sept?|oct|nov|dec)";
    let monthtext = format!("(?:{monthfull}|{monthabbr}|(?:XII|XI|X|IX|VIII|VII|VI|V|IV|III|II|I))");
    let t = "(?i:t)";
    let timeshort12 = format!("{hour12}[:.]{minutelz}{space}?{meridian}");
    let timelong12 = format!("{hour12}[:.]{minute}[:.]{secondlz}{space}?{meridian}");
    let timeshort24 = format!("{t}?{hour24}[:.]{minute}");
    let timelong24 = format!("{t}?{hour24}[:.]{minute}[:.]{second}");
    let iso8601normtz = format!("{t}?{hour24}[:.]{minute}[:.]{secondlz}{space}?(?:{tzcorrection}|{tz})");
    let datenoyear = format!("{monthtext}[ .\\t-]*{day}(?:[,.stndrh\\t ]+|\\x00)");
    let reltextnumber = "(?i:first|second|third|fourth|fifth|sixth|seventh|eighth|eight|ninth|tenth|eleventh|twelfth)";
    let reltexttext = "(?i:next|last|previous|this)";
    let reltextunit = format!(
        r"(?:(?i:ms)|\xC2\xB5(?i:s)|(?:(?i:msec|millisecond|microsecond|usec|sec|second|min|minute|hour|day|fortnight|forthnight|month|year)|\xC2\xB5(?i:sec))(?i:s)?|(?i:weeks)|{daytext})"
    );

    vec![
        (Rule::Yesterday, "(?i:yesterday)".into()),
        (Rule::Now, "(?i:now)".into()),
        (Rule::Noon, "(?i:noon)".into()),
        (Rule::MidnightToday, "(?i:midnight|today)".into()),
        (Rule::Tomorrow, "(?i:tomorrow)".into()),
        (Rule::Timestamp, "@-?[0-9]+".into()),
        (Rule::TimestampMs, r"@-?[0-9]+\.[0-9]{0,6}".into()),
        (Rule::FirstLastDayOf, "(?i:first day of|last day of)".into()),
        (
            Rule::BackFrontOf,
            format!("(?i:back of |front of ){hour24}(?:{space}?{meridian})?"),
        ),
        (
            Rule::WeekdayOf,
            format!("(?:{reltextnumber}|{reltexttext}){space}(?:{dayfulls}|{dayfull}|{dayabbr}){space}(?i:of)"),
        ),
        (
            Rule::Time12,
            format!("(?:{hour12}{space}?{meridian}|{timeshort12}|{timelong12})"),
        ),
        (
            Rule::MssqlTime,
            format!("{hour12}:{minutelz}:{secondlz}[:.][0-9]+{meridian}"),
        ),
        (
            Rule::Time24,
            format!("(?:{t}{hour24}|{timeshort24}|{timelong24}|{t}?{hour24}[:.]{minute}[:.]{second}{frac})"),
        ),
        (Rule::GnuNoColon, format!("{t}?{hour24lz}{minutelz}")),
        (Rule::Iso8601NoColon, format!("{t}?{hour24lz}{minutelz}{secondlz}")),
        (Rule::American, format!("{month}/{day}(?:/{year})?")),
        (
            Rule::Iso8601Date4,
            format!("(?:[+-]?{year4}-{monthlz}-{daylz}|{year4}/{monthlz}/{daylz}/?|{year4}/{month}/{day})"),
        ),
        (Rule::Iso8601Date2, format!("{year2}-{monthlz}-{daylz}")),
        (Rule::Iso8601DateX, format!("[+-][0-9]{{5,19}}-{monthlz}-{daylz}")),
        (Rule::GnuDateShorter, format!("{year4}-{month}")),
        (Rule::GnuDateShort, format!("{year}-{month}-{day}")),
        (Rule::DateFull, format!("{day}[ \\t.-]*{monthtext}[ \\t.-]*{year}")),
        (Rule::PointedDate4, format!("{day}[.\\t-]{month}[.-]{year4}")),
        (Rule::PointedDate2, format!("{day}[.\\t]{month}\\.{year2}")),
        (Rule::DateNoDay, format!("{monthtext}[ .\\t-]*{year4}")),
        (Rule::DateNoDayRev, format!("{year4}[ .\\t-]*{monthtext}")),
        (
            Rule::DateTextual,
            format!("(?:{monthtext}[ .\\t-]*{day}[,.stndrh\\t ]+{year}|{datenoyear})"),
        ),
        (Rule::DateNoYearRev, format!("{day}[ .\\t-]*{monthtext}")),
        (Rule::DateNoColon, format!("{year4}{monthlz}{daylz}")),
        (
            Rule::XmlRpc,
            format!(
                "(?:{year4}{monthlz}{daylz}T{hour24}:{minutelz}:{secondlz}|{year4}{monthlz}{daylz}{t}{hour24}{minutelz}{secondlz}|{year4}-{monthlz}-{daylz}T{hour24lz}:{minutelz}:{secondlz}{frac}(?:{tzcorrection})?|{year4}-{month}-{day}T{hour24}:{minute}:{second}|{year4}:{monthlz}:{daylz} {hour24lz}:{minutelz}:{secondlz})"
            ),
        ),
        (Rule::PgYdotd, format!("{year4}[.-]?{dayofyear}")),
        (Rule::IsoWeekday, format!("{year4}-?W{weekofyear}-?[0-7]")),
        (Rule::IsoWeek, format!("{year4}-?W{weekofyear}")),
        (Rule::PgTextShort, format!("{monthabbr}-{daylz}-{year}")),
        (Rule::PgTextReverse, format!("{year}-{monthabbr}-{daylz}")),
        (
            Rule::Clf,
            format!("{day}/{monthabbr}/{year4}:{hour24lz}:{minutelz}:{secondlz}{space}{tzcorrection}"),
        ),
        (Rule::Year4, year4.into()),
        (Rule::Ago, "(?i:ago)".into()),
        (Rule::DayText, daytext.clone()),
        (Rule::RelativeTextWeek, format!("{reltexttext}{space}(?i:week)")),
        (
            Rule::RelativeText,
            format!("(?:{reltextnumber}|{reltexttext}){space}{reltextunit}"),
        ),
        (Rule::MonthText, format!("(?:{monthfull}|{monthabbr})")),
        (Rule::Timezone, format!("(?:{tzcorrection}|{tz})")),
        (
            Rule::DateShortWithTime12,
            format!("{datenoyear}(?:{timeshort12}|{timelong12})"),
        ),
        (
            Rule::DateShortWithTime,
            format!("{datenoyear}(?:{timeshort24}|{timelong24}|{iso8601normtz})"),
        ),
        (
            Rule::RelativeNumber,
            format!("[+-]*[ \\t]*[0-9]{{1,13}}{space}?(?:{reltextunit}|(?i:week))"),
        ),
        (Rule::Separator, "[.,]".into()),
        (Rule::Space, space.into()),
        (Rule::Newline, r"[\x00\n]".into()),
        (Rule::Any, r"[\x00-\xFF]".into()),
    ]
}

struct Scanner {
    rules: Vec<Rule>,
    dfa: DFA,
}

static SCANNER: LazyLock<Scanner> = LazyLock::new(|| {
    let (rules, patterns): (Vec<Rule>, Vec<String>) = rules().into_iter().unzip();
    let dfa = DFA::builder()
        .configure(DFA::config().match_kind(MatchKind::All))
        .syntax(syntax::Config::new().unicode(false).utf8(false))
        .build_many(&patterns)
        .expect("timelib's rules compile");

    Scanner { rules, dfa }
});

/// The rule re2c would take at `start`, and where its token ends. No match falls to the last
/// rule, `Any`, which eats one byte as re2c's default rule does.
fn longest_match(cache: &mut Cache, buffer: &[u8], start: usize) -> (Rule, usize) {
    let scanner = &*SCANNER;
    let input = Input::new(buffer).range(start..).anchored(Anchored::Yes);
    let mut state = OverlappingState::start();
    let mut best: Option<(usize, usize)> = None;
    loop {
        scanner
            .dfa
            .try_search_overlapping_fwd(cache, &input, &mut state)
            .expect("the lazy DFA keeps its cache");
        let Some(found) = state.get_match() else { break };
        let candidate = (found.offset(), found.pattern().as_usize());
        best = match best {
            Some((end, rule)) if end > candidate.0 || (end == candidate.0 && rule < candidate.1) => Some((end, rule)),
            _ => Some(candidate),
        };
    }
    let (end, rule) = best.unwrap_or((start + 1, scanner.rules.len() - 1));

    (scanner.rules[rule], end)
}

/// A token being read, as the C helpers walk a `const char *`: past its end reads as NUL.
struct Cursor<'a> {
    text: &'a [u8],
    at: usize,
}

impl Cursor<'_> {
    fn peek(&self) -> u8 {
        self.peek_at(0)
    }

    fn peek_at(&self, ahead: usize) -> u8 {
        self.text.get(self.at + ahead).copied().unwrap_or(0)
    }

    fn bump(&mut self) {
        self.at += 1;
    }

    fn rest(&self) -> &[u8] {
        self.text.get(self.at..).unwrap_or(&[])
    }

    /// `timelib_get_nr_ex`: the number in up to `max` digits after skipping what isn't one, and
    /// how many digits it had.
    fn nr_ex(&mut self, max: usize) -> (i64, usize) {
        while !self.peek().is_ascii_digit() {
            if self.peek() == 0 {
                return (UNSET, 0);
            }
            self.bump();
        }
        let begin = self.at;
        while self.peek().is_ascii_digit() && self.at - begin < max {
            self.bump();
        }
        let digits = &self.text[begin..self.at];

        (strtoll(digits), digits.len())
    }

    fn nr(&mut self, max: usize) -> i64 {
        self.nr_ex(max).0
    }

    /// `timelib_skip_day_suffix`.
    fn skip_day_suffix(&mut self) {
        if is_space(self.peek()) {
            return;
        }
        let next = [self.peek().to_ascii_lowercase(), self.peek_at(1).to_ascii_lowercase()];
        if matches!(&next, b"nd" | b"rd" | b"st" | b"th") {
            self.at += 2;
        }
    }

    /// `timelib_get_frac_nr`: the fraction of a second, in microseconds.
    fn frac_nr(&mut self) -> i64 {
        while self.peek() != b'.' && self.peek() != b':' && !self.peek().is_ascii_digit() {
            if self.peek() == 0 {
                return UNSET;
            }
            self.bump();
        }
        let begin = self.at;
        while self.peek() == b'.' || self.peek() == b':' || self.peek().is_ascii_digit() {
            self.bump();
        }
        let digits: String = self.text[begin + 1..self.at]
            .iter()
            .take_while(|byte| byte.is_ascii_digit() || **byte == b'.')
            .map(|byte| char::from(*byte))
            .collect();
        let value = digits.parse::<f64>().unwrap_or(0.0);
        let exponent = 7 - i32::try_from(self.at - begin).unwrap_or(i32::MAX);

        #[allow(clippy::cast_possible_truncation)]
        let micros = (value * 10_f64.powi(exponent)) as i64;
        micros
    }

    /// `timelib_get_signed_nr`: a number with any run of signs before it, in up to `max` digits.
    fn signed_nr(&mut self, time: &mut Parsed, max: usize) -> i64 {
        while !self.peek().is_ascii_digit() && self.peek() != b'+' && self.peek() != b'-' {
            if self.peek() == 0 {
                time.errors += 1;
                return 0;
            }
            self.bump();
        }
        let mut negative = false;
        while self.peek() == b'+' || self.peek() == b'-' {
            negative ^= self.peek() == b'-';
            self.bump();
        }
        while !self.peek().is_ascii_digit() {
            if self.peek() == 0 {
                time.errors += 1;
                return 0;
            }
            self.bump();
        }
        let begin = self.at;
        while self.peek().is_ascii_digit() && self.at - begin < max {
            self.bump();
        }
        let digits = std::str::from_utf8(&self.text[begin..self.at]).unwrap_or("0");
        let signed = if negative {
            format!("-{digits}")
        } else {
            digits.to_owned()
        };

        signed.parse::<i64>().unwrap_or_else(|_| {
            time.errors += 1;
            0
        })
    }

    /// Reads a run of ASCII letters.
    fn word(&mut self) -> Vec<u8> {
        let begin = self.at;
        while self.peek().is_ascii_alphabetic() {
            self.bump();
        }

        self.text[begin..self.at].to_ascii_lowercase()
    }

    /// `timelib_get_relative_text`: `first`…`twelfth`, `next`, `last`, `previous` or `this`, with
    /// its behavior.
    fn relative_text(&mut self) -> (i64, i64) {
        while matches!(self.peek(), b' ' | b'\t' | b'-' | b'/') {
            self.bump();
        }
        match self.word().as_slice() {
            b"first" | b"next" => (1, 0),
            b"second" => (2, 0),
            b"third" => (3, 0),
            b"fourth" => (4, 0),
            b"fifth" => (5, 0),
            b"sixth" => (6, 0),
            b"seventh" => (7, 0),
            b"eight" | b"eighth" => (8, 0),
            b"ninth" => (9, 0),
            b"tenth" => (10, 0),
            b"eleventh" => (11, 0),
            b"twelfth" => (12, 0),
            b"last" | b"previous" => (-1, 0),
            b"this" => (0, 1),
            _ => (0, 0),
        }
    }

    /// `timelib_lookup_month`.
    fn lookup_month(&mut self) -> i64 {
        match self.word().as_slice() {
            b"jan" | b"january" | b"i" => 1,
            b"feb" | b"february" | b"ii" => 2,
            b"mar" | b"march" | b"iii" => 3,
            b"apr" | b"april" | b"iv" => 4,
            b"may" | b"v" => 5,
            b"jun" | b"june" | b"vi" => 6,
            b"jul" | b"july" | b"vii" => 7,
            b"aug" | b"august" | b"viii" => 8,
            b"sep" | b"sept" | b"september" | b"ix" => 9,
            b"oct" | b"october" | b"x" => 10,
            b"nov" | b"november" | b"xi" => 11,
            b"dec" | b"december" | b"xii" => 12,
            _ => 0,
        }
    }

    /// `timelib_get_month`.
    fn month(&mut self) -> i64 {
        while matches!(self.peek(), b' ' | b'\t' | b'-' | b'.' | b'/') {
            self.bump();
        }
        self.lookup_month()
    }

    /// `timelib_eat_spaces`.
    fn eat_spaces(&mut self) {
        loop {
            if matches!(self.peek(), b' ' | b'\t') {
                self.bump();
            } else if self.rest().starts_with(b"\xE2\x80\xAF") {
                self.at += 3;
            } else if self.rest().starts_with(b"\xC2\xA0") {
                self.at += 2;
            } else {
                break;
            }
        }
    }

    /// `timelib_lookup_relunit`: the unit and multiplier of the word up to a separator.
    fn relunit(&mut self) -> Option<(Unit, i64)> {
        let begin = self.at;
        while !matches!(
            self.peek(),
            0 | b' ' | b',' | b'\t' | b';' | b':' | b'/' | b'.' | b'-' | b'(' | b')'
        ) {
            self.bump();
        }
        let word = self.text[begin..self.at].to_ascii_lowercase();

        relunit(&word)
    }

    /// `timelib_meridian`: what `am` or `pm` adds to hour `h`.
    fn meridian(&mut self, h: i64) -> i64 {
        while !matches!(self.peek(), b'A' | b'a' | b'P' | b'p') {
            if self.peek() == 0 {
                break;
            }
            self.bump();
        }
        let shift = match self.peek() {
            b'a' | b'A' if h == 12 => -12,
            b'a' | b'A' => 0,
            _ if h != 12 => 12,
            _ => 0,
        };
        self.bump();
        if self.peek() == b'.' {
            self.bump();
        }
        if matches!(self.peek(), b'M' | b'm') {
            self.bump();
        }
        if self.peek() == b'.' {
            self.bump();
        }

        shift
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unit {
    Microsecond,
    Second,
    Minute,
    Hour,
    Day,
    Month,
    Year,
    Weekday,
    Special,
}

/// `timelib_relunit_lookup`.
fn relunit(word: &[u8]) -> Option<(Unit, i64)> {
    let found = match word {
        b"ms" | b"msec" | b"msecs" | b"millisecond" | b"milliseconds" => (Unit::Microsecond, 1000),
        b"\xc2\xb5s" | b"usec" | b"usecs" | b"\xc2\xb5sec" | b"\xc2\xb5secs" | b"microsecond" | b"microseconds" => {
            (Unit::Microsecond, 1)
        }
        b"sec" | b"secs" | b"second" | b"seconds" => (Unit::Second, 1),
        b"min" | b"mins" | b"minute" | b"minutes" => (Unit::Minute, 1),
        b"hour" | b"hours" => (Unit::Hour, 1),
        b"day" | b"days" => (Unit::Day, 1),
        b"week" | b"weeks" => (Unit::Day, 7),
        b"fortnight" | b"fortnights" | b"forthnight" | b"forthnights" => (Unit::Day, 14),
        b"month" | b"months" => (Unit::Month, 1),
        b"year" | b"years" => (Unit::Year, 1),
        b"mondays" | b"monday" | b"mon" => (Unit::Weekday, 1),
        b"tuesdays" | b"tuesday" | b"tue" => (Unit::Weekday, 2),
        b"wednesdays" | b"wednesday" | b"wed" => (Unit::Weekday, 3),
        b"thursdays" | b"thursday" | b"thu" => (Unit::Weekday, 4),
        b"fridays" | b"friday" | b"fri" => (Unit::Weekday, 5),
        b"saturdays" | b"saturday" | b"sat" => (Unit::Weekday, 6),
        b"sundays" | b"sunday" | b"sun" => (Unit::Weekday, 0),
        b"weekday" | b"weekdays" => (Unit::Special, 1),
        _ => return None,
    };

    Some(found)
}

/// strtoll on a run of digits, saturating as it does.
fn strtoll(digits: &[u8]) -> i64 {
    std::str::from_utf8(digits)
        .ok()
        .and_then(|text| text.parse::<i64>().ok())
        .unwrap_or(i64::MAX)
}

/// `TIMELIB_PROCESS_YEAR`: a year of one or two digits is in 1970–2069.
fn process_year(year: i64, length: usize) -> i64 {
    if year == UNSET || length >= 4 || year >= 100 {
        year
    } else if year < 70 {
        year + 2000
    } else {
        year + 1900
    }
}

/// `TIMELIB_HAVE_TIME`: false (and an error) when the string already gave a time.
fn have_time(time: &mut Parsed) -> bool {
    if time.have_time != 0 {
        time.errors += 1;
        return false;
    }
    time.have_time = 1;
    (time.h, time.i, time.s, time.us) = (0, 0, 0, 0);

    true
}

/// `TIMELIB_UNHAVE_TIME`.
fn unhave_time(time: &mut Parsed) {
    time.have_time = 0;
    (time.h, time.i, time.s, time.us) = (0, 0, 0, 0);
}

/// `TIMELIB_HAVE_DATE`.
fn have_date(time: &mut Parsed) -> bool {
    if time.have_date {
        time.errors += 1;
        return false;
    }
    time.have_date = true;

    true
}

/// `TIMELIB_UNHAVE_DATE`.
fn unhave_date(time: &mut Parsed) {
    time.have_date = false;
    (time.d, time.m, time.y) = (0, 0, 0);
}

/// `TIMELIB_HAVE_TZ`: a second zone is a warning, a third an error, and either drops the token.
fn have_zone(time: &mut Parsed) -> bool {
    if time.have_zone > 0 {
        if time.have_zone > 1 {
            time.errors += 1;
        } else {
            time.warnings += 1;
        }
        time.have_zone += 1;
        return false;
    }
    time.have_zone += 1;

    true
}

fn have_weekday_relative(time: &mut Parsed) {
    time.have_relative = true;
    time.relative.have_weekday_relative = true;
}

fn have_special_relative(time: &mut Parsed) {
    time.have_relative = true;
    time.relative.have_special_relative = true;
}

/// `add_with_overflow`.
fn add_relative(time: &mut Parsed, field: fn(&mut Relative) -> &mut i64, amount: i64, multiplier: i64) {
    let added = amount
        .checked_mul(multiplier)
        .and_then(|product| field(&mut time.relative).checked_add(product));
    match added {
        Some(value) => *field(&mut time.relative) = value,
        None => {
            time.errors += 1;
            let wrapped = field(&mut time.relative).wrapping_add(amount.wrapping_mul(multiplier));
            *field(&mut time.relative) = wrapped;
        }
    }
}

/// `timelib_set_relative`.
fn set_relative(cursor: &mut Cursor<'_>, amount: i64, behavior: i64, time: &mut Parsed, keep_time: bool) {
    let Some((unit, multiplier)) = cursor.relunit() else {
        return;
    };
    match unit {
        Unit::Microsecond => add_relative(time, |r| &mut r.us, amount, multiplier),
        Unit::Second => add_relative(time, |r| &mut r.s, amount, multiplier),
        Unit::Minute => add_relative(time, |r| &mut r.i, amount, multiplier),
        Unit::Hour => add_relative(time, |r| &mut r.h, amount, multiplier),
        Unit::Day => add_relative(time, |r| &mut r.d, amount, multiplier),
        Unit::Month => add_relative(time, |r| &mut r.m, amount, multiplier),
        Unit::Year => add_relative(time, |r| &mut r.y, amount, multiplier),
        Unit::Weekday => {
            have_weekday_relative(time);
            if !keep_time {
                unhave_time(time);
            }
            let weeks = if amount > 0 { amount - 1 } else { amount };
            time.relative.d = time.relative.d.wrapping_add(weeks.wrapping_mul(7));
            time.relative.weekday = multiplier;
            time.relative.weekday_behavior = behavior;
        }
        Unit::Special => {
            have_special_relative(time);
            if !keep_time {
                unhave_time(time);
            }
            time.relative.special = Special::Weekday;
            time.relative.special_amount = amount;
        }
    }
}

/// `timelib_parse_tz_cor`: the offset after the sign, in seconds, or `None` for a shape it
/// doesn't read.
fn tz_correction(cursor: &mut Cursor<'_>) -> Option<i64> {
    let begin = cursor.at;
    while cursor.peek().is_ascii_digit() || cursor.peek() == b':' {
        cursor.bump();
    }
    let text = &cursor.text[begin..cursor.at];
    let number = |part: &[u8]| -> i64 {
        let digits: Vec<u8> = part.iter().copied().take_while(u8::is_ascii_digit).collect();
        strtoll(&digits).min(i64::from(i32::MAX))
    };
    let hours = |value: i64| value * 3600;
    let minutes = |value: i64| value * 60;

    match text.len() {
        1 | 2 => Some(hours(number(text))),
        3 | 4 if text[1] == b':' => Some(hours(number(text)) + minutes(number(&text[2..]))),
        3 | 4 if text[2] == b':' => Some(hours(number(text)) + minutes(number(&text[3..]))),
        3 | 4 => {
            let value = number(text);
            Some(hours(value / 100) + minutes(value % 100))
        }
        5 if text[2] == b':' => Some(hours(number(text)) + minutes(number(&text[3..]))),
        6 => {
            let value = number(text);
            Some(hours(value / 10000) + minutes((value / 100) % 100) + value % 100)
        }
        8 if text[2] == b':' && text[5] == b':' => {
            Some(hours(number(text)) + minutes(number(&text[3..])) + number(&text[6..]))
        }
        _ => None,
    }
}

/// `timelib_parse_zone`: reads an offset, abbreviation or identifier into `time`, counting an
/// error when it names no zone.
fn parse_zone(cursor: &mut Cursor<'_>, time: &mut Parsed) {
    let mut parens = 0;
    while matches!(cursor.peek(), b' ' | b'\t' | b'(') {
        parens += usize::from(cursor.peek() == b'(');
        cursor.bump();
    }
    if cursor.rest().starts_with(b"GMT") && matches!(cursor.peek_at(3), b'+' | b'-') {
        cursor.at += 3;
    }

    let found = match cursor.peek() {
        sign @ (b'+' | b'-') => {
            cursor.bump();
            time.zone = Zone::Offset;
            time.dst = 0;
            let offset = tz_correction(cursor);
            time.z = offset.map_or(0, |seconds| if sign == b'-' { -seconds } else { seconds });
            offset.is_some()
        }
        _ => {
            let begin = cursor.at;
            while cursor.peek().is_ascii_alphanumeric() || matches!(cursor.peek(), b'/' | b'_' | b'-' | b'+') {
                cursor.bump();
            }
            let word = std::str::from_utf8(&cursor.text[begin..cursor.at]).unwrap_or("");
            let abbreviation = (word.len() < 6).then(|| abbreviation(word)).flatten();
            let mut found = false;
            time.z = 0;
            if let Some((is_dst, offset)) = abbreviation {
                time.zone = Zone::Abbreviation;
                time.dst = i64::from(is_dst);
                time.z = i64::from(offset) - time.dst * 3600;
                found = true;
            }
            if (!found || word == "UTC")
                && let Ok(zone) = TimeZone::get(word)
            {
                time.zone = Zone::Identifier(zone);
                found = true;
            }
            found
        }
    };
    if !found {
        time.errors += 1;
    }
    while parens > 0 && cursor.peek() == b')' {
        cursor.bump();
        parens -= 1;
    }
}

/// `abbr_search`: `utc` and `gmt`, then the first entry of the abbreviation table.
fn abbreviation(word: &str) -> Option<(bool, i32)> {
    let lower = word.to_ascii_lowercase();
    if lower == "utc" || lower == "gmt" {
        return Some((false, 0));
    }

    ABBREVIATIONS
        .iter()
        .find(|(name, ..)| *name == lower)
        .map(|(_, is_dst, offset)| (*is_dst, *offset))
}

/// The part of a time-with-zone rule after the time: a zone when anything is left.
fn trailing_zone(cursor: &mut Cursor<'_>, time: &mut Parsed) {
    if cursor.peek() != 0 {
        parse_zone(cursor, time);
    }
}

/// Reads `:MM[:SS[.frac]]` after the hour, as the 24-hour rules do.
fn minutes_and_seconds(cursor: &mut Cursor<'_>, time: &mut Parsed, fraction: bool) {
    if matches!(cursor.peek(), b':' | b'.') {
        time.i = cursor.nr(2);
        if matches!(cursor.peek(), b':' | b'.') {
            time.s = cursor.nr(2);
            if fraction && cursor.peek() == b'.' {
                time.us = cursor.frac_nr();
            }
        }
    }
}

/// The action of `rule` on its token.
#[allow(clippy::too_many_lines)]
fn act(rule: Rule, token: &[u8], time: &mut Parsed) {
    let mut cursor = Cursor { text: token, at: 0 };
    let c = &mut cursor;
    match rule {
        Rule::Yesterday | Rule::Tomorrow => {
            time.have_relative = true;
            unhave_time(time);
            time.relative.d = if rule == Rule::Yesterday { -1 } else { 1 };
        }
        Rule::Now | Rule::Separator | Rule::Space | Rule::Newline => {}
        Rule::Noon => {
            unhave_time(time);
            have_time(time);
            time.h = 12;
        }
        Rule::MidnightToday => unhave_time(time),
        Rule::Timestamp | Rule::TimestampMs => {
            time.have_relative = true;
            unhave_date(time);
            unhave_time(time);
            if !have_zone(time) {
                return;
            }
            let negative = c.peek_at(1) == b'-';
            let seconds = c.signed_nr(time, 24);
            let mut micros = 0;
            if rule == Rule::TimestampMs {
                let before = c.at;
                let fraction = c.signed_nr(time, 6);
                let digits = i32::try_from(c.at - before).unwrap_or(7);
                micros = fraction * 10_i64.pow(u32::try_from(7 - digits).unwrap_or(0));
                if negative {
                    micros = -micros;
                }
            }
            (time.y, time.m, time.d) = (1970, 1, 1);
            (time.h, time.i, time.s, time.us) = (0, 0, 0, 0);
            time.relative.s = time.relative.s.wrapping_add(seconds);
            if rule == Rule::TimestampMs {
                time.relative.us = micros;
            }
            time.zone = Zone::Offset;
            (time.z, time.dst) = (0, 0);
        }
        Rule::FirstLastDayOf => {
            time.have_relative = true;
            time.relative.first_last_day_of = if matches!(c.peek(), b'l' | b'L') {
                FirstLast::Last
            } else {
                FirstLast::First
            };
        }
        Rule::BackFrontOf => {
            unhave_time(time);
            have_time(time);
            if c.peek() == b'b' {
                time.h = c.nr(2);
                time.i = 15;
            } else {
                time.h = c.nr(2) - 1;
                time.i = 45;
            }
            if c.peek() != 0 {
                c.eat_spaces();
                time.h += c.meridian(time.h);
            }
        }
        Rule::WeekdayOf => {
            have_special_relative(time);
            let (amount, behavior) = c.relative_text();
            c.eat_spaces();
            if amount > 0 {
                time.relative.special = Special::DayOfWeekInMonth;
                set_relative(c, amount, 1, time, false);
            } else {
                time.relative.special = Special::LastDayOfWeekInMonth;
                set_relative(c, amount, behavior, time, false);
            }
        }
        Rule::Time12 => {
            if !have_time(time) {
                return;
            }
            time.h = c.nr(2);
            if matches!(c.peek(), b':' | b'.') {
                time.i = c.nr(2);
                if matches!(c.peek(), b':' | b'.') {
                    time.s = c.nr(2);
                }
            }
            c.eat_spaces();
            time.h += c.meridian(time.h);
        }
        Rule::MssqlTime => {
            if !have_time(time) {
                return;
            }
            time.h = c.nr(2);
            time.i = c.nr(2);
            if matches!(c.peek(), b':' | b'.') {
                time.s = c.nr(2);
                if matches!(c.peek(), b':' | b'.') {
                    time.us = c.frac_nr();
                }
            }
            c.eat_spaces();
            time.h += c.meridian(time.h);
        }
        Rule::Time24 => {
            if !have_time(time) {
                return;
            }
            time.h = c.nr(2);
            minutes_and_seconds(c, time, true);
            trailing_zone(c, time);
        }
        Rule::GnuNoColon => match time.have_time {
            0 => {
                time.h = c.nr(2);
                time.i = c.nr(2);
                time.s = 0;
                time.have_time += 1;
            }
            1 => {
                time.y = c.nr(4);
                time.have_time += 1;
            }
            _ => time.errors += 1,
        },
        Rule::Iso8601NoColon => {
            if !have_time(time) {
                return;
            }
            time.h = c.nr(2);
            time.i = c.nr(2);
            time.s = c.nr(2);
            trailing_zone(c, time);
        }
        Rule::American => {
            if !have_date(time) {
                return;
            }
            time.m = c.nr(2);
            time.d = c.nr(2);
            if c.peek() == b'/' {
                let (year, length) = c.nr_ex(4);
                time.y = process_year(year, length);
            }
        }
        Rule::Iso8601Date4 => {
            if !have_date(time) {
                return;
            }
            time.y = c.signed_nr(time, 4);
            time.m = c.nr(2);
            time.d = c.nr(2);
        }
        Rule::Iso8601Date2 | Rule::GnuDateShort => {
            if !have_date(time) {
                return;
            }
            let (year, length) = c.nr_ex(4);
            time.m = c.nr(2);
            time.d = c.nr(2);
            time.y = process_year(year, length);
        }
        Rule::Iso8601DateX => {
            if !have_date(time) {
                return;
            }
            time.y = c.signed_nr(time, 19);
            time.m = c.nr(2);
            time.d = c.nr(2);
        }
        Rule::GnuDateShorter => {
            if !have_date(time) {
                return;
            }
            let (year, length) = c.nr_ex(4);
            time.m = c.nr(2);
            time.d = 1;
            time.y = process_year(year, length);
        }
        Rule::DateFull => {
            if !have_date(time) {
                return;
            }
            time.d = c.nr(2);
            c.skip_day_suffix();
            time.m = c.month();
            let (year, length) = c.nr_ex(4);
            time.y = process_year(year, length);
        }
        Rule::PointedDate4 => {
            if !have_date(time) {
                return;
            }
            time.d = c.nr(2);
            time.m = c.nr(2);
            time.y = c.nr(4);
        }
        Rule::PointedDate2 => {
            if !have_date(time) {
                return;
            }
            time.d = c.nr(2);
            time.m = c.nr(2);
            let (year, length) = c.nr_ex(2);
            time.y = process_year(year, length);
        }
        Rule::DateNoDay => {
            if !have_date(time) {
                return;
            }
            time.m = c.month();
            let (year, length) = c.nr_ex(4);
            time.d = 1;
            time.y = process_year(year, length);
        }
        Rule::DateNoDayRev => {
            if !have_date(time) {
                return;
            }
            let (year, length) = c.nr_ex(4);
            time.m = c.month();
            time.d = 1;
            time.y = process_year(year, length);
        }
        Rule::DateTextual | Rule::PgTextShort => {
            if !have_date(time) {
                return;
            }
            time.m = c.month();
            time.d = c.nr(2);
            let (year, length) = c.nr_ex(4);
            time.y = process_year(year, length);
        }
        Rule::DateNoYearRev => {
            if !have_date(time) {
                return;
            }
            time.d = c.nr(2);
            c.skip_day_suffix();
            time.m = c.month();
        }
        Rule::DateNoColon => {
            if !have_date(time) {
                return;
            }
            time.y = c.nr(4);
            time.m = c.nr(2);
            time.d = c.nr(2);
        }
        Rule::XmlRpc => {
            if !have_time(time) || !have_date(time) {
                return;
            }
            time.y = c.nr(4);
            time.m = c.nr(2);
            time.d = c.nr(2);
            time.h = c.nr(2);
            time.i = c.nr(2);
            time.s = c.nr(2);
            if c.peek() == b'.' {
                time.us = c.frac_nr();
                trailing_zone(c, time);
            }
        }
        Rule::PgYdotd => {
            if !have_date(time) {
                return;
            }
            let (year, length) = c.nr_ex(4);
            time.d = c.nr(3);
            time.m = 1;
            time.y = process_year(year, length);
        }
        Rule::IsoWeekday | Rule::IsoWeek => {
            if !have_date(time) {
                return;
            }
            time.have_relative = true;
            time.y = c.nr(4);
            let week = c.nr(2);
            let day = if rule == Rule::IsoWeekday { c.nr(1) } else { 1 };
            (time.m, time.d) = (1, 1);
            time.relative.d = daynr_from_weeknr(time.y, week, day);
        }
        Rule::PgTextReverse => {
            if !have_date(time) {
                return;
            }
            let (year, length) = c.nr_ex(4);
            time.m = c.month();
            time.d = c.nr(2);
            time.y = process_year(year, length);
        }
        Rule::Clf => {
            if !have_time(time) || !have_date(time) {
                return;
            }
            time.d = c.nr(2);
            time.m = c.month();
            time.y = c.nr(4);
            time.h = c.nr(2);
            time.i = c.nr(2);
            time.s = c.nr(2);
            c.eat_spaces();
            parse_zone(c, time);
        }
        Rule::Year4 => time.y = c.nr(4),
        Rule::Ago => {
            let relative = &mut time.relative;
            for field in [
                &mut relative.y,
                &mut relative.m,
                &mut relative.d,
                &mut relative.h,
                &mut relative.i,
                &mut relative.s,
                &mut relative.weekday,
            ] {
                *field = field.wrapping_neg();
            }
            if relative.weekday == 0 {
                relative.weekday = -7;
            }
            if relative.have_special_relative && relative.special == Special::Weekday {
                relative.special_amount = relative.special_amount.wrapping_neg();
            }
        }
        Rule::DayText => {
            have_weekday_relative(time);
            unhave_time(time);
            if let Some((_, weekday)) = c.relunit() {
                time.relative.weekday = weekday;
            }
            if time.relative.weekday_behavior != 2 {
                time.relative.weekday_behavior = 1;
            }
        }
        Rule::RelativeTextWeek => {
            time.have_relative = true;
            while c.peek() != 0 {
                let before = c.at;
                let (amount, behavior) = c.relative_text();
                c.eat_spaces();
                set_relative(c, amount, behavior, time, false);
                time.relative.weekday_behavior = 2;
                if !time.relative.have_weekday_relative {
                    have_weekday_relative(time);
                    time.relative.weekday = 1;
                }
                if c.at == before {
                    break;
                }
            }
        }
        Rule::RelativeText => {
            time.have_relative = true;
            while c.peek() != 0 {
                let before = c.at;
                let (amount, behavior) = c.relative_text();
                c.eat_spaces();
                set_relative(c, amount, behavior, time, false);
                if c.at == before {
                    break;
                }
            }
        }
        Rule::MonthText => {
            if !have_date(time) {
                return;
            }
            time.m = c.lookup_month();
        }
        Rule::Timezone => {
            if !have_zone(time) {
                return;
            }
            c.eat_spaces();
            parse_zone(c, time);
        }
        Rule::DateShortWithTime12 | Rule::DateShortWithTime => {
            if !have_date(time) {
                return;
            }
            time.m = c.month();
            time.d = c.nr(2);
            if !have_time(time) {
                return;
            }
            time.h = c.nr(2);
            time.i = c.nr(2);
            let seconds_separator = if rule == Rule::DateShortWithTime12 {
                matches!(c.peek(), b':' | b'.')
            } else {
                c.peek() == b':'
            };
            if seconds_separator {
                time.s = c.nr(2);
                if c.peek() == b'.' {
                    time.us = c.frac_nr();
                }
            }
            if rule == Rule::DateShortWithTime12 {
                time.h += c.meridian(time.h);
            } else {
                trailing_zone(c, time);
            }
        }
        Rule::RelativeNumber => {
            time.have_relative = true;
            while c.peek() != 0 {
                let before = c.at;
                let amount = c.signed_nr(time, 24);
                c.eat_spaces();
                set_relative(c, amount, 1, time, true);
                if c.at == before {
                    break;
                }
            }
        }
        Rule::Any => time.errors += 1,
    }
}

/// `timelib_daynr_from_weeknr`.
fn daynr_from_weeknr(year: i64, week: i64, day: i64) -> i64 {
    let dow = day_of_week(year, 1, 1);
    let first = -(if dow > 4 { dow - 7 } else { dow });

    first + (week - 1) * 7 + day
}

/// `timelib_day_of_week`: 0 for Sunday.
pub fn day_of_week(y: i64, m: i64, d: i64) -> i64 {
    (days_from_civil(y, m, d) + 4).rem_euclid(7)
}

/// Days from 1970-01-01 to a proleptic Gregorian date, for any year.
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let year_of_era = y - era * 400;
    let day_of_year = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;

    era * 146_097 + day_of_era - 719_468
}

/// The date `days` from 1970-01-01.
pub fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z - era * 146_097;
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let d = day_of_year - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };

    (year_of_era + era * 400 + i64::from(m <= 2), m, d)
}

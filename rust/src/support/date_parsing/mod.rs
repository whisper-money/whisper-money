//! Reads the dates people and banks write: relative (`next monday`), partial or with a zone.
//!
//! It accepts and rejects what PHP's `strtotime` and `date_parse` do (timelib, ported in
//! [`scanner`]), so a date a form or an import took before still reads as the same day. On top are
//! the layers the app reads dates through: `Carbon::parse`, Eloquent's date casts and Laravel's
//! `date` and date comparison rules. The default timezone is UTC, and "now" is the app's clock.

mod scanner;
mod zones;

use laravel::time::Timestamp;
use laravel::time::civil::DateTime as CivilDateTime;
use laravel::time::tz::TimeZone;

use scanner::{FirstLast, Parsed, Special, UNSET, Zone, day_of_week};
pub use scanner::{civil_from_days, days_from_civil, days_in_month};

/// A point in time as PHP's `DateTime` holds it: the wall clock where it was written, and that
/// place's offset from UTC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Moment {
    pub year: i64,
    pub month: i64,
    pub day: i64,
    pub hour: i64,
    pub minute: i64,
    pub second: i64,
    pub micros: i64,
    /// Seconds east of UTC.
    pub offset: i64,
}

impl Moment {
    /// Midnight of `day` at `offset` seconds east of UTC: `Carbon::parse('Y-m-d')` in UTC.
    #[must_use]
    pub fn midnight(day: laravel::time::civil::Date, offset: i64) -> Self {
        Self {
            year: i64::from(day.year()),
            month: i64::from(day.month()),
            day: i64::from(day.day()),
            hour: 0,
            minute: 0,
            second: 0,
            micros: 0,
            offset,
        }
    }

    /// Microseconds since the Unix epoch.
    #[must_use]
    pub fn instant(&self) -> i64 {
        self.timestamp() * 1_000_000 + self.micros
    }

    /// `diffInDays($other)` as Carbon computes it: whole days and the fraction of the next one,
    /// negative when `other` is earlier. Offsets are fixed, so a day is always 24 hours.
    #[must_use]
    #[allow(clippy::cast_precision_loss, reason = "Carbon divides in floats too")]
    pub fn days_until(&self, other: &Self) -> f64 {
        const DAY: i64 = 86_400_000_000;
        let span = other.instant() - self.instant();
        let (whole, to_end) = (span.abs() / DAY, span.abs() % DAY);
        let days = (whole * (DAY - to_end) + (whole + 1) * to_end) as f64 / DAY as f64;

        if span < 0 { -days } else { days }
    }

    /// `getTimestamp()`.
    pub fn timestamp(&self) -> i64 {
        days_from_civil(self.year, self.month, self.day) * 86_400 + self.hour * 3600 + self.minute * 60 + self.second
            - self.offset
    }

    /// `toDateString()`, or `None` for a year MySQL's `DATE` can't hold.
    pub fn date(&self) -> Option<laravel::time::civil::Date> {
        let year = i16::try_from(self.year).ok()?;
        laravel::time::civil::Date::new(year, i8::try_from(self.month).ok()?, i8::try_from(self.day).ok()?).ok()
    }

    /// The wall clock alone, or `None` for a year [`date`](Self::date) can't hold.
    pub fn wall(&self) -> Option<laravel::time::civil::DateTime> {
        let time = laravel::time::civil::Time::new(
            i8::try_from(self.hour).ok()?,
            i8::try_from(self.minute).ok()?,
            i8::try_from(self.second).ok()?,
            i32::try_from(self.micros * 1000).ok()?,
        );

        Some(self.date()?.to_datetime(time.ok()?))
    }

    /// `format('Y-m-d H:i:s')`.
    pub fn date_time_string(&self) -> String {
        format!(
            "{} {:02}:{:02}:{:02}",
            self.date_string(),
            self.hour,
            self.minute,
            self.second
        )
    }

    /// `format('P')`.
    pub fn offset_string(&self) -> String {
        let sign = if self.offset < 0 { '-' } else { '+' };
        let offset = self.offset.abs();

        format!("{sign}{:02}:{:02}", offset / 3600, offset % 3600 / 60)
    }

    /// `format('Y-m-d')`, any year written as PHP writes it.
    pub fn date_string(&self) -> String {
        let sign = if self.year < 0 { "-" } else { "" };
        format!("{sign}{:04}-{:02}-{:02}", self.year.abs(), self.month, self.day)
    }

    fn from_timestamp(seconds: i64, micros: i64, offset: i64) -> Self {
        let local = seconds + offset;
        let (year, month, day) = civil_from_days(local.div_euclid(86_400));
        let of_day = local.rem_euclid(86_400);

        Self {
            year,
            month,
            day,
            hour: of_day / 3600,
            minute: of_day % 3600 / 60,
            second: of_day % 60,
            micros,
            offset,
        }
    }
}

/// What `date_parse()` reports of a string: its date fields (`false` when absent) and whether it
/// had errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateParts {
    pub year: Option<i64>,
    pub month: Option<i64>,
    pub day: Option<i64>,
    pub hour: Option<i64>,
    pub minute: Option<i64>,
    pub second: Option<i64>,
    pub error_count: usize,
    pub warning_count: usize,
}

/// `date_parse($text)`.
pub fn date_parse(text: &str) -> DateParts {
    let parsed = scanner::parse(text.as_bytes());
    let field = |value: i64| (value != UNSET).then_some(value);

    DateParts {
        year: field(parsed.y),
        month: field(parsed.m),
        day: field(parsed.d),
        hour: field(parsed.h),
        minute: field(parsed.i),
        second: field(parsed.s),
        error_count: parsed.errors,
        warning_count: parsed.warnings,
    }
}

/// `strtotime($text) !== false`.
pub fn strtotime_reads(text: &str) -> bool {
    scanner::parse(text.as_bytes()).errors == 0
}

/// `checkdate($month, $day, $year)`, `false` read as 0.
pub fn checkdate(month: Option<i64>, day: Option<i64>, year: Option<i64>) -> bool {
    let (month, day, year) = (month.unwrap_or(0), day.unwrap_or(0), year.unwrap_or(0));

    (1..=12).contains(&month) && (1..=32_767).contains(&year) && day >= 1 && day <= days_in_month(year, month)
}

/// `new DateTime($text)` at `now`, in the default timezone, or `None` where it throws.
pub fn date_time(text: &str, now: Timestamp) -> Option<Moment> {
    let parsed = scanner::parse(text.as_bytes());
    if parsed.errors > 0 {
        return None;
    }

    resolve(parsed, now)
}

/// `Carbon::parse($text)`: a timestamp after `@` (every run of digits in it summed, as Carbon
/// reads one), a number that isn't 1 to 14 plain digits as a timestamp, anything else as
/// `new DateTime()` reads it.
pub fn carbon_parse(text: &str, now: Timestamp) -> Option<Moment> {
    if let Some(timestamp) = text.strip_prefix('@') {
        return Some(carbon_timestamp(timestamp));
    }
    let plain_digits = (1..=14).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit());
    if is_numeric(text) && !plain_digits {
        return Some(carbon_timestamp(text));
    }

    date_time(text, now)
}

/// Eloquent's `asDateTime()` on a string, as a date cast writes it: a number is a timestamp,
/// `Y-m-d` is that day, `Y-m-d H:i:s` that moment, anything else `Carbon::parse`.
pub fn eloquent_date(text: &str, now: Timestamp) -> Option<Moment> {
    if is_numeric(text) {
        return Some(carbon_timestamp(text));
    }
    // PCRE's `$` lets `Y-m-d` end in a newline, which `createFromFormat('Y-m-d')` then refuses.
    if text
        .strip_suffix('\n')
        .is_some_and(|date| standard_date(date).is_some())
    {
        return None;
    }
    if let Some((year, month, day)) = standard_date(text) {
        let (year, month, day) = civil_from_days(days_from_civil(year, month, 1) + day - 1);
        return Some(Moment {
            year,
            month,
            day,
            hour: 0,
            minute: 0,
            second: 0,
            micros: 0,
            offset: 0,
        });
    }
    if let Some(moment) = storage_format(text) {
        return Some(moment);
    }

    carbon_parse(text, now)
}

/// Laravel's `date` rule on a string or a number as PHP prints it.
pub fn is_date(text: &str) -> bool {
    if !strtotime_reads(text) {
        return false;
    }
    let parts = date_parse(text);

    checkdate(parts.month, parts.day, parts.year)
}

/// The timestamp Laravel's date comparison rules read a value as (`Date::parse`), or `None`
/// where Carbon throws.
pub fn comparison_timestamp(text: &str, now: Timestamp) -> Option<i64> {
    carbon_parse(text, now).map(|moment| moment.timestamp())
}

/// PHP's `<=>` on two `getDateTimestamp()` results, `null` where Carbon read nothing: `null`
/// compares as `false`, and against it a timestamp as whether it is non-zero.
pub fn compare_timestamps(value: Option<i64>, other: Option<i64>) -> std::cmp::Ordering {
    match (value, other) {
        (Some(value), Some(other)) => value.cmp(&other),
        _ => (value.is_some_and(|at| at != 0)).cmp(&other.is_some_and(|at| at != 0)),
    }
}

/// `App\Rules\StorableDate`'s year: a leading run of four or more digits before `-`, `/` or `.`
/// as written, or else the year `date_parse()` reads when it reads one without errors.
pub fn storable_year(text: &str) -> Option<i64> {
    let written = text.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    let digits = written.bytes().take_while(u8::is_ascii_digit).count();
    if digits >= 4 && matches!(written.as_bytes().get(digits), Some(b'-' | b'/' | b'.')) {
        return Some(written[..digits].parse().unwrap_or(i64::MAX));
    }
    let parts = date_parse(text);

    if parts.error_count == 0 { parts.year } else { None }
}

/// PHP's `is_numeric` on a string: an optionally signed decimal, with an optional exponent,
/// between whitespace.
pub fn is_numeric(text: &str) -> bool {
    const WHITESPACE: [char; 6] = [' ', '\t', '\n', '\r', '\x0b', '\x0c'];
    let body = text.trim_matches(WHITESPACE);
    let body = body.strip_prefix(['+', '-']).unwrap_or(body);
    let (mantissa, exponent) = match body.find(['e', 'E']) {
        Some(at) => (&body[..at], Some(&body[at + 1..])),
        None => (body, None),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    let exponent_is_number = exponent.is_none_or(|exponent| {
        let exponent = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
        !exponent.is_empty() && digits(exponent)
    });

    digits(whole) && digits(fraction) && !(whole.is_empty() && fraction.is_empty()) && exponent_is_number
}

/// `Carbon::createFromTimestampUTC()` on a string, after `getIntegerAndDecimalParts()`: the
/// sign of its first character, and the sum of every chunk of digits and dots in it.
pub fn carbon_timestamp(text: &str) -> Moment {
    let negative = text.starts_with('-');
    let (mut integer, mut decimal) = (0_i64, 0_f64);
    for chunk in text.split(|c: char| !c.is_ascii_digit() && c != '.') {
        let (whole, fraction) = chunk.split_once('.').unwrap_or((chunk, ""));
        integer = integer.saturating_add(cast_to_int(whole));
        decimal += format!("0.{fraction}").parse::<f64>().unwrap_or(0.0);
    }
    #[allow(clippy::cast_possible_truncation)]
    let overflow = decimal.floor() as i64;
    integer += overflow;
    decimal -= decimal.floor();
    let sign = if negative { -1 } else { 1 };
    #[allow(clippy::cast_possible_truncation)]
    let micros = (decimal * 1_000_000.0).round() as i64 * sign;
    let seconds = integer * sign + micros.div_euclid(1_000_000);

    Moment::from_timestamp(seconds, micros.rem_euclid(1_000_000), 0)
}

/// `(int)` on a run of digits (and dots): its leading digits, saturating.
fn cast_to_int(text: &str) -> i64 {
    let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return 0;
    }

    digits.parse().unwrap_or(i64::MAX)
}

/// `isStandardDateFormat()`: `^(\d{4})-(\d{1,2})-(\d{1,2})$`.
fn standard_date(text: &str) -> Option<(i64, i64, i64)> {
    let mut parts = text.splitn(3, '-');
    let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
    let digits = |part: &str, lengths: std::ops::RangeInclusive<usize>| {
        lengths.contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_digit())
    };
    if !(digits(year, 4..=4) && digits(month, 1..=2) && digits(day, 1..=2)) {
        return None;
    }

    Some((year.parse().ok()?, month.parse().ok()?, day.parse().ok()?))
}

/// `Date::createFromFormat('Y-m-d H:i:s', $text)`, its fields overflowing into the next ones.
fn storage_format(text: &str) -> Option<Moment> {
    let (date, time) = text.split_once(' ')?;
    let mut date_parts = date.splitn(3, '-');
    let mut time_parts = time.splitn(3, ':');
    let digits = |part: Option<&str>, lengths: std::ops::RangeInclusive<usize>| -> Option<i64> {
        let part = part?;
        (lengths.contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_digit())).then(|| part.parse().ok())?
    };
    let year = digits(date_parts.next(), 4..=4)?;
    let month = digits(date_parts.next(), 1..=2)?;
    let day = digits(date_parts.next(), 1..=2)?;
    let hour = digits(time_parts.next(), 1..=2)?;
    let minute = digits(time_parts.next(), 2..=2)?;
    let second = digits(time_parts.next(), 2..=2)?;
    let mut time = Time::at(year, month, day, hour, minute, second, 0);
    time.normalize();

    Some(time.moment(0))
}

/// The fields `timelib_update_ts` works on.
#[derive(Debug, Clone, Copy)]
struct Time {
    y: i64,
    m: i64,
    d: i64,
    h: i64,
    i: i64,
    s: i64,
    us: i64,
}

impl Time {
    #[allow(clippy::too_many_arguments)]
    fn at(y: i64, m: i64, d: i64, h: i64, i: i64, s: i64, us: i64) -> Self {
        Self { y, m, d, h, i, s, us }
    }

    /// `timelib_do_normalize`: each field carried into the next, days into months last.
    fn normalize(&mut self) {
        self.s += self.us.div_euclid(1_000_000);
        self.us = self.us.rem_euclid(1_000_000);
        self.i += self.s.div_euclid(60);
        self.s = self.s.rem_euclid(60);
        self.h += self.i.div_euclid(60);
        self.i = self.i.rem_euclid(60);
        self.d += self.h.div_euclid(24);
        self.h = self.h.rem_euclid(24);
        self.y += (self.m - 1).div_euclid(12);
        self.m = (self.m - 1).rem_euclid(12) + 1;
        (self.y, self.m, self.d) = civil_from_days(days_from_civil(self.y, self.m, 1) + self.d - 1);
    }

    fn moment(&self, offset: i64) -> Moment {
        Moment {
            year: self.y,
            month: self.m,
            day: self.d,
            hour: self.h,
            minute: self.i,
            second: self.s,
            micros: self.us,
            offset,
        }
    }
}

/// `php_date_initialize()`: fills what the string left out from `now` in the string's zone (or
/// UTC), then runs `timelib_update_ts` and reads the result back in that zone.
fn resolve(parsed: Parsed, now: Timestamp) -> Option<Moment> {
    // Beyond this, PHP's arithmetic overflows into nonsense nobody sends a date as.
    const LIMIT: i64 = 100_000_000;
    let zone = ResolvedZone::of(&parsed);
    let now = zone.local(now.as_second(), i64::from(now.subsec_microsecond()));

    let mut time = Time::at(parsed.y, parsed.m, parsed.d, parsed.h, parsed.i, parsed.s, parsed.us);
    if parsed.have_date && parsed.have_time == 0 {
        (time.h, time.i, time.s, time.us) = (0, 0, 0, 0);
    }
    let any_set = [time.y, time.m, time.d, time.h, time.i, time.s]
        .iter()
        .any(|field| *field != UNSET);
    if time.us == UNSET {
        time.us = if any_set { 0 } else { now.micros };
    }
    let fill = |value: i64, from_now: i64| if value == UNSET { from_now } else { value };
    time.y = fill(time.y, now.year);
    time.m = fill(time.m, now.month);
    time.d = fill(time.d, now.day);
    time.h = fill(time.h, now.hour);
    time.i = fill(time.i, now.minute);
    time.s = fill(time.s, now.second);
    if [time.y, time.m, time.d].iter().any(|field| field.abs() > LIMIT) {
        return None;
    }

    adjust(&mut time, &parsed);
    if [time.y, time.d].iter().any(|field| field.abs() > LIMIT * 400) {
        return None;
    }

    Some(zone.read_back(&time))
}

/// `do_adjust_special_early`, `do_adjust_relative` and `do_adjust_special`.
fn adjust(time: &mut Time, parsed: &Parsed) {
    let mut relative = parsed.relative.clone();

    if relative.have_special_relative {
        match relative.special {
            Special::DayOfWeekInMonth => {
                time.d = 1;
                time.m += relative.m;
                relative.m = 0;
            }
            Special::LastDayOfWeekInMonth => {
                time.d = 1;
                time.m += relative.m + 1;
                relative.m = 0;
            }
            Special::None | Special::Weekday => {}
        }
    }
    first_last_day_of(time, relative.first_last_day_of);
    time.normalize();

    if relative.have_weekday_relative {
        adjust_for_weekday(time, &mut relative);
    }
    time.normalize();
    if parsed.have_relative {
        time.us += relative.us;
        time.s += relative.s;
        time.i += relative.i;
        time.h += relative.h;
        time.d += relative.d;
        time.m += relative.m;
        time.y += relative.y;
    }
    first_last_day_of(time, relative.first_last_day_of);
    time.normalize();

    if relative.have_special_relative && relative.special == Special::Weekday {
        adjust_special_weekday(time, relative.special_amount);
    }
    time.normalize();
}

fn first_last_day_of(time: &mut Time, which: FirstLast) {
    match which {
        FirstLast::First => time.d = 1,
        FirstLast::Last => {
            time.d = 0;
            time.m += 1;
        }
        FirstLast::None => {}
    }
}

/// `do_adjust_for_weekday`.
fn adjust_for_weekday(time: &mut Time, relative: &mut scanner::Relative) {
    let current = day_of_week(time.y, time.m, time.d);
    if relative.weekday_behavior == 2 {
        if current == 0 && relative.weekday != 0 {
            relative.weekday -= 7;
        }
        if relative.weekday == 0 && current != 0 {
            relative.weekday = 7;
        }
        time.d += relative.weekday - current;
        return;
    }
    let mut difference = relative.weekday - current;
    if (relative.d < 0 && difference < 0) || (relative.d >= 0 && difference <= -relative.weekday_behavior) {
        difference += 7;
    }
    if relative.weekday >= 0 {
        time.d += difference;
    } else {
        time.d -= 7 - (relative.weekday.abs() - current);
    }
}

/// `do_adjust_special_weekday`: `N weekdays`, skipping weekends.
fn adjust_special_weekday(time: &mut Time, count: i64) {
    let dow = day_of_week(time.y, time.m, time.d);
    time.d += (count / 5) * 7;
    let rem = count % 5;
    if count > 0 {
        if rem == 0 {
            if dow == 0 {
                time.d -= 2;
            } else if dow == 6 {
                time.d -= 1;
            }
        } else if dow == 6 {
            time.d += 1;
        } else if dow + rem > 5 {
            time.d += 2;
        }
    } else if rem == 0 {
        if dow == 6 {
            time.d += 2;
        } else if dow == 0 {
            time.d += 1;
        }
    } else if dow == 0 {
        time.d -= 1;
    } else if dow + rem < 1 {
        time.d -= 2;
    }
    time.d += rem;
}

/// The zone a parsed string ends up in: its own, or the default (UTC).
enum ResolvedZone {
    Fixed(i64),
    Named(TimeZone),
}

impl ResolvedZone {
    fn of(parsed: &Parsed) -> Self {
        match &parsed.zone {
            Zone::Offset => Self::Fixed(parsed.z),
            Zone::Abbreviation => Self::Fixed(parsed.z + parsed.dst * 3600),
            Zone::Identifier(zone) => Self::Named(zone.clone()),
            Zone::None => Self::Fixed(0),
        }
    }

    /// `timelib_unixtime2local`: the wall clock at a timestamp.
    fn local(&self, seconds: i64, micros: i64) -> Moment {
        let offset = match self {
            Self::Fixed(offset) => *offset,
            Self::Named(zone) => i64::from(zone.to_offset(clamped(seconds)).seconds()),
        };

        Moment::from_timestamp(seconds, micros, offset)
    }

    /// `do_adjust_timezone` then `timelib_update_from_sse`: the wall clock as it reads in the
    /// zone once turned into a timestamp.
    fn read_back(&self, time: &Time) -> Moment {
        match self {
            Self::Fixed(offset) => time.moment(*offset),
            Self::Named(zone) => {
                let civil = i16::try_from(time.y).ok().and_then(|year| {
                    CivilDateTime::new(
                        year,
                        i8::try_from(time.m).ok()?,
                        i8::try_from(time.d).ok()?,
                        i8::try_from(time.h).ok()?,
                        i8::try_from(time.i).ok()?,
                        i8::try_from(time.s).ok()?,
                        0,
                    )
                    .ok()
                });
                match civil.and_then(|civil| civil.to_zoned_datetime(zone.clone()).ok()) {
                    Some(zoned) => {
                        let offset = i64::from(zoned.offset().seconds());
                        Moment::from_timestamp(zoned.timestamp().as_second(), time.us, offset)
                    }
                    None => {
                        let edge = if time.y < 0 { i64::MIN } else { i64::MAX };
                        time.moment(i64::from(zone.to_offset(clamped(edge)).seconds()))
                    }
                }
            }
        }
    }
}

/// The instant at `seconds`, or the nearest one jiff holds: a zone's rules are read at its edges
/// beyond them.
fn clamped(seconds: i64) -> Timestamp {
    let seconds = seconds.clamp(Timestamp::MIN.as_second(), Timestamp::MAX.as_second());

    Timestamp::from_second(seconds).unwrap_or(Timestamp::UNIX_EPOCH)
}

//! The day MySQL stores when a string is written into a `DATE` column, as the PHP app writes the
//! dates it keeps as sent (a `date:Y-m-d` cast doesn't convert them): `str_to_datetime()` of
//! MySQL 8.4 (`mysys/my_time.cc`), in the strict SQL mode Laravel connects with, then a time zone
//! displacement turned into the session's time zone, UTC, and the fraction rounded into the
//! second.

use laravel::time::civil::Date;

use super::date_parsing::{civil_from_days, days_from_civil, days_in_month};

/// `MYTIME_MAX_VALUE`: the last second a time zone displacement converts within.
const LAST_CONVERTIBLE_SECOND: i64 = 32_536_771_199;

/// The day MySQL stores for `text`, or `None` when strict mode refuses it (an "Incorrect date
/// value" error). A value with a displacement that lands before 1901 is stored as `0000-00-00`,
/// which no `Date` holds: `None` too.
pub fn stored(text: &str) -> Option<Date> {
    let parsed = parse(text.as_bytes())?;
    let mut fields = Fields::from(&parsed);
    // A DATE keeps no fraction: half a second or more rounds into the next one.
    if parsed.micros + i64::from(parsed.nanos >= 500) >= 500_000 {
        // Rounding is date arithmetic, which knows no year 0.
        if parsed.year == 0 {
            return None;
        }
        fields.add_seconds(1);
    }
    if let Some(displacement) = parsed.displacement {
        fields = in_utc(fields, displacement)?;
    }

    Date::new(
        i16::try_from(fields.year).ok()?,
        i8::try_from(fields.month).ok()?,
        i8::try_from(fields.day).ok()?,
    )
    .ok()
}

struct Parsed {
    year: i64,
    month: i64,
    day: i64,
    hour: i64,
    minute: i64,
    second: i64,
    micros: i64,
    /// The first digit past the sixth of the fraction, times 100.
    nanos: i64,
    displacement: Option<i64>,
}

#[derive(Clone, Copy)]
struct Fields {
    year: i64,
    month: i64,
    day: i64,
    seconds_of_day: i64,
}

impl Fields {
    fn from(parsed: &Parsed) -> Self {
        Self {
            year: parsed.year,
            month: parsed.month,
            day: parsed.day,
            seconds_of_day: parsed.hour * 3600 + parsed.minute * 60 + parsed.second,
        }
    }

    fn epoch_seconds(self) -> i64 {
        days_from_civil(self.year, self.month, self.day) * 86_400 + self.seconds_of_day
    }

    fn add_seconds(&mut self, seconds: i64) {
        let at = self.epoch_seconds() + seconds;
        (self.year, self.month, self.day) = civil_from_days(at.div_euclid(86_400));
        self.seconds_of_day = at.rem_euclid(86_400);
    }
}

/// `convert_time_zone_displacement()` into UTC, and the TIMESTAMP range check the store makes
/// after: `localtime_r` gives a zero date for a year before 1901 (stored as `0000-00-00`), and any
/// other value outside 1970 to 3001 is out of range.
fn in_utc(fields: Fields, displacement: i64) -> Option<Fields> {
    if fields.month < 1 || fields.day < 1 {
        return None;
    }
    let utc = fields.epoch_seconds() - displacement;
    let (year, month, day) = civil_from_days(utc.div_euclid(86_400));
    if year <= 1900 || !(1..=LAST_CONVERTIBLE_SECOND).contains(&utc) {
        return None;
    }

    Some(Fields {
        year,
        month,
        day,
        seconds_of_day: utc.rem_euclid(86_400),
    })
}

/// C's `isspace`.
fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// `time_zone_displacement_to_seconds()`: `{+-}HH:MM`, then only spaces.
fn time_zone_displacement(text: &[u8]) -> Option<i64> {
    if text.len() < 6 {
        return None;
    }
    let sign = match text[0] {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let digit = |at: usize| text[at].is_ascii_digit().then(|| i64::from(text[at] - b'0'));
    let hours = digit(1)? * 10 + digit(2)?;
    if text[3] != b':' {
        return None;
    }
    let minutes = digit(4)? * 10 + digit(5)?;
    let seconds = hours * 3600 + minutes * 60;
    if minutes >= 60 || seconds > 14 * 3600 || (sign == -1 && seconds == 0) {
        return None;
    }
    if !text[6..].iter().all(|byte| is_space(*byte)) {
        return None;
    }

    Some(seconds * sign)
}

/// `str_to_datetime()` with the flags of a strict-mode `DATE` store (`TIME_FUZZY_DATE`,
/// `TIME_NO_ZERO_IN_DATE`, `TIME_NO_ZERO_DATE`): `None` for every value it refuses or warns about,
/// which strict mode turns into an error.
fn parse(text: &[u8]) -> Option<Parsed> {
    const MAX_DATE_PARTS: usize = 8;
    const ALLOW_SPACE: usize = (1 << 2) | (1 << 6);

    let end = text.len();
    let mut at = text.iter().take_while(|byte| is_space(**byte)).count();
    if at == end || !text[at].is_ascii_digit() {
        return None;
    }
    let digits = text[at..]
        .iter()
        .take_while(|byte| byte.is_ascii_digit() || **byte == b'T')
        .count();
    let internal = at + digits == end || text[at + digits] == b'.';
    let internal_year_length = if digits == 4 || digits == 8 || digits >= 14 {
        4
    } else {
        2
    };
    let mut field_length: usize = if internal { internal_year_length } else { 4 };

    let mut date = [0_i64; MAX_DATE_PARTS];
    let mut date_len = [0_usize; MAX_DATE_PARTS];
    let mut not_zero_date = 0_i64;
    let mut displacement = None;
    let mut last_field_pos = at;
    let mut i = 0;
    while i < MAX_DATE_PARTS - 1 && at != end && text[at].is_ascii_digit() {
        let start = at;
        let mut value = i64::from(text[at] - b'0');
        at += 1;
        let scan_until_delimiter = !internal && i != 6;
        while at != end
            && text[at].is_ascii_digit()
            && (scan_until_delimiter || {
                field_length -= 1;
                field_length != 0
            })
        {
            value = value * 10 + i64::from(text[at] - b'0');
            at += 1;
            if value > 999_999 {
                return None;
            }
        }
        date_len[i] = at - start;
        date[i] = value;
        not_zero_date |= value;
        field_length = 2;

        last_field_pos = at;
        if at == end {
            i += 1;
            break;
        }
        if i == 2 && text[at] == b'T' {
            at += 1;
            i += 1;
            continue;
        }
        if i == 5 {
            if text[at] == b'.' {
                at += 1;
                last_field_pos = at;
                field_length = 6;
            } else if text[at].is_ascii_digit() {
                i += 1;
                break;
            } else if matches!(text[at], b'+' | b'-') {
                displacement = Some(time_zone_displacement(&text[at..])?);
                at = end;
                last_field_pos = at;
            }
            i += 1;
            continue;
        }
        if i == 6 && matches!(text[at], b'+' | b'-') {
            displacement = Some(time_zone_displacement(&text[at..])?);
            at = end;
        }
        while at != end && (text[at].is_ascii_punctuation() || is_space(text[at])) {
            if is_space(text[at]) && ALLOW_SPACE & (1 << i) == 0 {
                return None;
            }
            at += 1;
        }
        if i == 6 {
            i += 1;
        }
        last_field_pos = at;
        i += 1;
    }

    let number_of_fields = i;
    let year_length = if internal { internal_year_length } else { date_len[0] };
    if year_length == 0 {
        return None;
    }
    let fraction_digits = date_len[6];
    let micros = date[6] * 10_i64.pow(u32::try_from(6_usize.saturating_sub(fraction_digits)).unwrap_or(0));
    let mut year = date[0];
    if year_length == 2 && not_zero_date != 0 {
        year += if year < 70 { 2000 } else { 1900 };
    }
    let [_, month, day, hour, minute, second, ..] = date;
    let out_of_range = year > 9999 || month > 12 || day > 31 || hour > 23 || minute > 59 || second > 59;
    if number_of_fields < 3 || out_of_range || not_zero_date == 0 || month == 0 || day == 0 {
        return None;
    }
    // `calc_days_in_year()` gives year 0 no leap day.
    if day > days_in_month(year, month) || (year == 0 && month == 2 && day == 29) {
        return None;
    }

    let mut at = last_field_pos;
    let mut nanos = 0;
    if fraction_digits == 6 && at != end && text[at].is_ascii_digit() {
        nanos = 100 * i64::from(text[at] - b'0');
        at += text[at..].iter().take_while(|byte| byte.is_ascii_digit()).count();
    }
    if at != end && matches!(text[at], b'+' | b'-') {
        displacement = Some(time_zone_displacement(&text[at..])?);
    } else if !text[at..].iter().all(|byte| is_space(*byte)) {
        return None;
    }

    Some(Parsed {
        year,
        month,
        day,
        hour,
        minute,
        second,
        micros,
        nanos,
        displacement,
    })
}

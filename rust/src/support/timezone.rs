//! PHP's `new DateTimeZone($name)`, which decides whether a user's stored timezone counts.

use laravel::time::tz::{Offset, TimeZone};

/// The zone PHP's `new DateTimeZone($name)` would build, or `None` where it throws. Besides IANA
/// names in any case (`europe/madrid`) and abbreviations (`EST`), PHP takes UTC offsets: `+02:00`,
/// `-0530`, `+2`, and `GMT+2`.
#[must_use]
pub fn parse(name: &str) -> Option<TimeZone> {
    TimeZone::get(name).ok().or_else(|| offset(name))
}

fn offset(name: &str) -> Option<TimeZone> {
    let signed = name
        .strip_prefix("GMT")
        .or_else(|| name.strip_prefix("UTC"))
        .unwrap_or(name);
    let (sign, digits) = match signed.split_at_checked(1)? {
        ("+", digits) => (1, digits),
        ("-", digits) => (-1, digits),
        _ => return None,
    };
    let (hours, minutes) = match digits.split_once(':') {
        Some((hours, minutes)) => (hours, minutes),
        None if digits.len() > 2 => digits.split_at(digits.len() - 2),
        None => (digits, "0"),
    };

    if hours.is_empty() || hours.len() > 2 || !hours.chars().chain(minutes.chars()).all(|c| c.is_ascii_digit()) {
        return None;
    }

    let seconds = sign * (hours.parse::<i32>().ok()? * 3600 + minutes.parse::<i32>().ok()? * 60);

    Some(TimeZone::fixed(Offset::from_seconds(seconds).ok()?))
}

#[cfg(test)]
mod tests {
    use super::parse;

    /// What PHP 8.5's `new DateTimeZone($name)` accepts, and the UTC offset each zone has on
    /// 2026-01-15 (winter in the north).
    #[test]
    fn it_accepts_what_php_accepts() {
        let instant: laravel::time::Timestamp = "2026-01-15T12:00:00Z".parse().unwrap();

        for (name, seconds) in [
            ("Europe/Madrid", Some(3600)),
            ("europe/madrid", Some(3600)),
            ("EST", Some(-5 * 3600)),
            ("CET", Some(3600)),
            ("UTC", Some(0)),
            ("utc", Some(0)),
            ("US/Eastern", Some(-5 * 3600)),
            ("Etc/GMT+2", Some(-2 * 3600)),
            ("+02:00", Some(2 * 3600)),
            ("-0530", Some(-(5 * 3600 + 30 * 60))),
            ("GMT+2", Some(2 * 3600)),
            ("Mars/Olympus_Mons", None),
            ("", None),
        ] {
            let offset = parse(name).map(|zone| zone.to_offset(instant).seconds());

            assert_eq!(offset, seconds, "{name:?}");
        }
    }
}

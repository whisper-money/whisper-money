//! PHP's `new DateTimeZone($name)`, which decides whether a user's stored timezone counts.

use laravel::time::tz::{Offset, TimeZone};

use super::timezone_aliases::BACKWARD_COMPATIBLE;
use super::timezone_countries::TIMEZONE_COUNTRIES;

/// The zone PHP's `new DateTimeZone($name)` would build, or `None` where it throws. Besides IANA
/// names in any case (`europe/madrid`) and abbreviations (`EST`), PHP takes UTC offsets: `+02:00`,
/// `-0530`, `+2`, and `GMT+2`.
#[must_use]
pub fn parse(name: &str) -> Option<TimeZone> {
    TimeZone::get(name).ok().or_else(|| offset(name))
}

/// Whether `name` is one of PHP's `timezone_identifiers_list(DateTimeZone::ALL_WITH_BC)`, as
/// written there: unlike [`parse`], no other casing, abbreviation or offset.
#[must_use]
pub fn is_identifier(name: &str) -> bool {
    TIMEZONE_COUNTRIES
        .binary_search_by(|(identifier, _)| identifier.cmp(&name))
        .is_ok()
}

/// Whether `name` is one of PHP's `timezone_identifiers_list()`: an [`is_identifier`] that isn't a
/// backward-compatible alias such as `US/Eastern`.
#[must_use]
pub fn is_canonical_identifier(name: &str) -> bool {
    is_identifier(name) && BACKWARD_COMPATIBLE.binary_search(&name).is_err()
}

/// The two-letter country a timezone sits in (`Asia/Kolkata` is `IN`), or `None` for a zone with
/// no country (`UTC`) or a name PHP doesn't know: `App\Support\TimezoneCountry::of()`.
#[must_use]
pub fn country_of(name: &str) -> Option<&'static str> {
    TIMEZONE_COUNTRIES
        .binary_search_by(|(identifier, _)| identifier.cmp(&name))
        .ok()
        .and_then(|index| TIMEZONE_COUNTRIES[index].1)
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
    use super::{country_of, is_identifier, parse};

    /// The lookups binary-search the generated table.
    #[test]
    fn the_timezone_table_is_sorted() {
        let identifiers: Vec<&str> = super::TIMEZONE_COUNTRIES
            .iter()
            .map(|(identifier, _)| *identifier)
            .collect();

        assert!(identifiers.is_sorted());
    }

    #[test]
    fn it_places_a_timezone_in_its_country() {
        assert_eq!(country_of("Asia/Kolkata"), Some("IN"));
        assert_eq!(country_of("Asia/Calcutta"), Some("IN"));
        assert_eq!(country_of("America/Bogota"), Some("CO"));
        assert_eq!(country_of("Europe/Madrid"), Some("ES"));
        assert_eq!(country_of("Atlantic/Canary"), Some("ES"));
        assert_eq!(country_of("America/Mexico_City"), Some("MX"));
        assert_eq!(country_of(""), None);
        assert_eq!(country_of("UTC"), None);
        assert_eq!(country_of("Not/AZone"), None);
        assert!(is_identifier("Asia/Calcutta"));
        assert!(!is_identifier("asia/calcutta"));
        assert!(!is_identifier("Not/AZone"));
    }

    /// The list in `pricing.rs` is written out by hand, so it is held to the rule PHP builds it with.
    #[test]
    fn the_latam_timezones_are_the_american_ones_outside_the_north() {
        let by_the_rule: Vec<&str> = super::TIMEZONE_COUNTRIES
            .iter()
            .filter(|(timezone, country)| {
                timezone.starts_with("America/")
                    && country.is_some_and(|country| !["US", "CA", "GL", "PM", "BM"].contains(&country))
            })
            .map(|(timezone, _)| *timezone)
            .collect();

        assert_eq!(crate::pricing::latam_timezones(), by_the_rule);
        assert!(crate::pricing::latam_timezones().contains(&"America/Bogota"));
    }

    /// What PHP 8.5's `new DateTimeZone($name)` accepts, and the UTC offset each zone has on
    /// 2026-01-15 (winter in the north).
    #[test]
    fn it_accepts_known_zones_and_offsets() {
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

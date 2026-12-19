//! PHP's date strings against PHP: the strings `fixtures/php-time-by-php.php` read through
//! `date_parse()`, `strtotime()`, Laravel's `date`, date comparison rules and date casts, the
//! `StorableDate` rule and `Carbon::parse()`, read again here.

use app::support::php_time::{self, Moment};
use laravel::time::Timestamp;
use serde_json::Value;

const FIXTURE: &str = include_str!("fixtures/php-time-by-php.json");

fn full(moment: &Moment) -> String {
    format!(
        "{}.{:06} {}",
        moment.date_time_string(),
        moment.micros,
        moment.offset_string()
    )
}

fn number(value: &Value) -> Option<i64> {
    value.as_i64()
}

#[test]
fn strings_read_as_php_reads_them() {
    let fixture: Value = serde_json::from_str(FIXTURE).expect("the fixture");
    let now: Timestamp = format!("{}Z", fixture["now"].as_str().unwrap().replace(' ', "T"))
        .parse()
        .unwrap();
    let mut mismatches = Vec::new();

    let cases = fixture["cases"].as_array().unwrap();
    for case in cases {
        let text = case["text"].as_str().unwrap();
        let expected = &case["date_parse"];
        let parts = php_time::date_parse(text);
        let mut ours = serde_json::json!({
            "date_parse": {
                "year": parts.year, "month": parts.month, "day": parts.day,
                "hour": parts.hour, "minute": parts.minute, "second": parts.second,
                "error_count": parts.error_count, "warning_count": parts.warning_count,
            },
            "strtotime": php_time::strtotime_reads(text),
            "date": php_time::is_date(text),
            "storable": php_time::storable_year(text).is_none_or(|year| (1900..=9999).contains(&year)),
        });
        let mut theirs = serde_json::json!({
            "date_parse": {
                "year": number(&expected["year"]), "month": number(&expected["month"]),
                "day": number(&expected["day"]), "hour": number(&expected["hour"]),
                "minute": number(&expected["minute"]), "second": number(&expected["second"]),
                "error_count": expected["error_count"], "warning_count": expected["warning_count"],
            },
            "strtotime": case["strtotime"],
            "date": case["date"],
            "storable": case["storable"],
        });
        if case["date"].as_bool() == Some(true) {
            ours["carbon"] = php_time::carbon_parse(text, now).as_ref().map(full).into();
            ours["cast"] = php_time::eloquent_date(text, now)
                .map(|moment| moment.date_time_string())
                .into();
            let compared = |bound: &str| {
                php_time::compare_timestamps(
                    php_time::comparison_timestamp(text, now),
                    php_time::comparison_timestamp(bound, now),
                )
            };
            ours["after_1900"] = compared("1900-01-01").is_ge().into();
            ours["until_today"] = compared("today").is_le().into();
            for key in ["carbon", "cast", "after_1900", "until_today"] {
                theirs[key] = case[key].clone();
            }
        }
        if ours != theirs {
            mismatches.push(format!("{text:?}\n  php:  {theirs}\n  rust: {ours}"));
        }
    }

    assert!(
        mismatches.is_empty(),
        "{} of {} strings read otherwise:\n{}",
        mismatches.len(),
        cases.len(),
        mismatches.join("\n")
    );
}

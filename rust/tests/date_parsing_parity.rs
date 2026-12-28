//! The date strings of `fixtures/date-strings.json`, read here as PHP reads them: the parser is a
//! port of its `date_parse()` and `strtotime()`. Also the `date` rule, the date comparison rules,
//! the date casts and the storable-date rule over the same strings.

use app::http::handlers::api_v1::input::overflowing_ymd;
use app::support::date_parsing::{self, Moment};
use laravel::time::Timestamp;
use serde_json::Value;

const FIXTURE: &str = include_str!("fixtures/date-strings.json");

fn full(moment: &Moment) -> String {
    format!(
        "{}.{:06} {}",
        moment.date_time_string(),
        moment.micros,
        moment.offset_string()
    )
}

/// `format('Y-m-d')`: the year at least four digits, signed when negative.
fn padded_day(day: laravel::time::civil::Date) -> String {
    let year = i32::from(day.year());
    let sign = if year < 0 { "-" } else { "" };
    format!("{sign}{:04}-{:02}-{:02}", year.abs(), day.month(), day.day())
}

fn number(value: &Value) -> Option<i64> {
    value.as_i64()
}

#[test]
fn strings_read_as_recorded() {
    let fixture: Value = serde_json::from_str(FIXTURE).expect("the fixture");
    let now: Timestamp = format!("{}Z", fixture["now"].as_str().unwrap().replace(' ', "T"))
        .parse()
        .unwrap();
    let mut mismatches = Vec::new();

    let cases = fixture["cases"].as_array().unwrap();
    for case in cases {
        let text = case["text"].as_str().unwrap();
        let expected = &case["date_parse"];
        let parts = date_parsing::date_parse(text);
        let mut ours = serde_json::json!({
            "date_parse": {
                "year": parts.year, "month": parts.month, "day": parts.day,
                "hour": parts.hour, "minute": parts.minute, "second": parts.second,
                "error_count": parts.error_count, "warning_count": parts.warning_count,
            },
            "strtotime": date_parsing::strtotime_reads(text),
            "date": date_parsing::is_date(text),
            "storable": date_parsing::storable_year(text).is_none_or(|year| (1900..=9999).contains(&year)),
            // A year past 9999 doesn't fit a `Date`, so those days are left out.
            "ymd": overflowing_ymd(text).map(padded_day),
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
            "ymd": case["ymd"].as_str().filter(|day| day.len() == 10 || day.starts_with('-')),
        });
        if case["date"].as_bool() == Some(true) {
            ours["carbon"] = date_parsing::carbon_parse(text, now).as_ref().map(full).into();
            ours["cast"] = date_parsing::eloquent_date(text, now)
                .map(|moment| moment.date_time_string())
                .into();
            let compared = |bound: &str| {
                date_parsing::compare_timestamps(
                    date_parsing::comparison_timestamp(text, now),
                    date_parsing::comparison_timestamp(bound, now),
                )
            };
            ours["after_1900"] = compared("1900-01-01").is_ge().into();
            ours["until_today"] = compared("today").is_le().into();
            for key in ["carbon", "cast", "after_1900", "until_today"] {
                theirs[key] = case[key].clone();
            }
        }
        if ours != theirs {
            mismatches.push(format!("{text:?}\n  recorded: {theirs}\n  actual:   {ours}"));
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

//! The day MySQL stores for a string written into a `DATE` column, against MySQL: the strings
//! `fixtures/mysql-dates-by-mysql.json` inserted, read again here.

use app::support::mysql_date;
use serde_json::Value;

const FIXTURE: &str = include_str!("fixtures/mysql-dates-by-mysql.json");

#[test]
fn strings_store_as_mysql_stores_them() {
    let cases: Vec<Value> = serde_json::from_str(FIXTURE).expect("the fixture");
    let mut mismatches = Vec::new();
    for case in &cases {
        let text = case["text"].as_str().unwrap();
        // `0000-00-00`, which a displaced value before 1901 becomes, is no day: refused here.
        let expected = case["stored"].as_str().filter(|day| *day != "0000-00-00");
        let ours = mysql_date::stored(text).map(|day| day.to_string());
        if ours.as_deref() != expected {
            mismatches.push(format!("{text:?}: MySQL {expected:?}, actual {ours:?}"));
        }
    }

    assert!(
        mismatches.is_empty(),
        "{} of {} strings stored otherwise:\n{}",
        mismatches.len(),
        cases.len(),
        mismatches.join("\n")
    );
}

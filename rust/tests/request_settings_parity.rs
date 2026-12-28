//! The settings read against a request: the language and format locale (`format_locales.*`) of
//! random `Accept-Language` headers, the plan a `?plan=` names and the admins an `ADMIN_EMAIL`
//! lists, as `fixtures/request-settings.json` recorded them.

use app::actions::create_new_user::signup_plan;
use app::config::accounts::parse_admin_emails;
use app::locale;
use serde_json::{Value, json};

const FIXTURE: &str = include_str!("fixtures/request-settings.json");

#[test]
fn request_settings_read_as_recorded() {
    let fixture: Value = serde_json::from_str(FIXTURE).expect("the fixture");
    let mut mismatches = Vec::new();
    let mut cases = 0;

    for case in fixture["locales"].as_array().unwrap() {
        let header = case["header"].as_str();
        let language = case["language"].as_str();
        let ours = json!({
            "detected_language": locale::language_from_header(header),
            "requested": locale::requested_format_locale(header),
            "format_locale": locale::format_locale_from_header(header, language),
            "fallback": locale::fallback_format_locale(language),
        });
        let theirs = json!({
            "detected_language": case["detected_language"],
            "requested": case["requested"],
            "format_locale": case["format_locale"],
            "fallback": case["fallback"],
        });
        if ours != theirs {
            mismatches.push(format!("{header:?} / {language:?}: recorded {theirs}, actual {ours}"));
        }
        cases += 1;
    }

    for case in fixture["plans"].as_array().unwrap() {
        let value = case["value"].as_str();
        let ours = signup_plan(value);
        if ours != case["plan"].as_str() {
            mismatches.push(format!("plan {value:?}: recorded {}, actual {ours:?}", case["plan"]));
        }
        cases += 1;
    }

    for case in fixture["admins"].as_array().unwrap() {
        let value = case["value"].as_str().unwrap();
        let ours = json!(parse_admin_emails(value));
        if ours != case["emails"] {
            mismatches.push(format!(
                "ADMIN_EMAIL {value:?}: recorded {}, actual {ours}",
                case["emails"]
            ));
        }
        cases += 1;
    }

    assert!(
        mismatches.is_empty(),
        "{} of {cases} cases differ:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}

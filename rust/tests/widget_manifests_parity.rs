//! What the manifest validator says of a few hundred random manifests, against PHP's
//! `ManifestValidator`: the errors, field by field and in PHP's order, or the manifest it hands
//! back. `fixtures/widget-manifests.json` wrote them.

use crate::support::first_difference;
use app::services::widgets::manifest;
use serde_json::{Map, Value, json};

#[test]
fn the_manifest_validator_says_what_was_recorded() {
    let cases: Vec<Value> = serde_json::from_str(include_str!("fixtures/widget-manifests.json")).expect("the fixture");
    let (mut mismatches, mut crashes) = (Vec::new(), 0);

    for (index, case) in cases.iter().enumerate() {
        if case.get("crash").is_some() {
            crashes += 1;
            continue;
        }
        let rust = match manifest::validate(&case["manifest"]) {
            Ok(valid) => json!({ "valid": valid }),
            Err(errors) => {
                let errors: Map<String, Value> = errors
                    .into_iter()
                    .map(|(field, messages)| (field, json!(messages)))
                    .collect();
                json!({ "errors": errors })
            }
        };
        let recorded = case.get("valid").map_or_else(
            || json!({ "errors": case["errors"] }),
            |valid| json!({ "valid": valid }),
        );
        let order = |value: &Value| {
            value["errors"]
                .as_object()
                .map(|errors| errors.keys().cloned().collect::<Vec<_>>())
        };
        if let Some(difference) = first_difference("manifest", &rust, &recorded) {
            mismatches.push(format!("manifest {index}: {difference}"));
        } else if order(&rust) != order(&recorded) {
            mismatches.push(format!(
                "manifest {index}: errors in another order: {:?} {:?}",
                order(&rust),
                order(&recorded)
            ));
        }
    }

    assert!(
        mismatches.is_empty(),
        "{} of {} manifests differ from PHP:\n{}",
        mismatches.len(),
        cases.len(),
        mismatches.iter().take(40).cloned().collect::<Vec<_>>().join("\n")
    );
    let valid = cases.iter().filter(|case| case.get("valid").is_some()).count();
    println!(
        "{} manifests ({valid} valid) match PHP, but for {crashes} PHP crashes on: a blank string where an array belongs",
        cases.len() - crashes
    );
}

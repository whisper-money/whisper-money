//! The "Recurring charges" panel: what `fixtures/forecast-recurring.json` built from random users'
//! rows, built here again from the same rows at the same instants.

use crate::support::{first_difference, replay};
use app::models::User;
use app::services::forecast::recurring;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

/// The history without what the recording predates: the charge's concepts.
fn as_recorded(mut history: Value) -> Value {
    let fields = history.as_object_mut().expect("an object");
    fields.remove("concepts");
    fields.remove("canLinkConcepts");
    fields.remove("createdByUser");
    for transaction in fields["transactions"].as_array_mut().expect("transactions") {
        transaction.as_object_mut().expect("an object").remove("linkId");
    }

    history
}

/// The panel without what came after the recording; nothing in it was reworded.
fn panel_as_recorded(mut panel: Value) -> Value {
    let fields = panel.as_object_mut().expect("an object");
    assert_eq!(fields.remove("suggestions"), Some(serde_json::json!([])));
    for charge in fields["charges"].as_array_mut().expect("charges") {
        let charge = charge.as_object_mut().expect("an object");
        assert_eq!(charge.remove("changedConcept"), Some(Value::Null));
        assert_eq!(charge.remove("createdByUser"), Some(Value::Bool(false)));
    }

    panel
}

/// Replays every scenario: its recorded rows inserted, then each recorded day.
#[laravel::test]
async fn recurring_charges_match_the_recorded_ones(app: Application) -> laravel::Result<()> {
    let scenarios: Vec<Value> = serde_json::from_str(include_str!("fixtures/forecast-recurring.json"))?;
    let mut compared = 0;
    let mut mismatches = Vec::new();

    for (index, scenario) in scenarios.iter().enumerate() {
        replay(&scenario["sql"]).await?;
        let user_id: Uuid = scenario["user"].as_str().expect("a user").parse()?;
        let space_id: Uuid = scenario["space"].as_str().expect("a space").parse()?;

        for expected in scenario["days"].as_array().expect("days") {
            app.travel_to(expected["now"].as_str().expect("an instant").parse::<Timestamp>()?);
            let user = User::find(user_id).await?.expect("the user");
            let label = format!("scenario {index}, {}", expected["now"]);
            compared += 1;

            let panel = panel_as_recorded(recurring::present(&user, space_id).await?);
            if let Some(difference) = first_difference("panel", &panel, &expected["panel"]) {
                mismatches.push(format!("{label}: {difference}"));
            }
            for wanted in expected["histories"].as_array().expect("histories") {
                let key = wanted["key"].as_str().expect("a key");
                let Some(charge) = recurring::find(&user, space_id, key).await? else {
                    mismatches.push(format!("{label}: no charge {key}"));
                    continue;
                };
                let history = as_recorded(recurring::history_of(&user, space_id, &charge).await?);
                if let Some(difference) = first_difference(&format!("history {key}"), &history, &wanted["history"]) {
                    mismatches.push(format!("{label}: {difference}"));
                }
            }
        }
    }

    assert!(compared >= 45, "only {compared} days compared");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );

    Ok(())
}

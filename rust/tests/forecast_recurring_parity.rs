//! The "Recurring charges" panel against PHP: what `fixtures/forecast-recurring-by-php.php` built
//! from random users' rows, built here again from the same rows at the same instants.

use crate::support::{first_difference, replay};
use app::models::User;
use app::services::forecast::recurring;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

/// Replays every scenario: its rows inserted as PHP left them, then each day PHP built.
#[laravel::test]
async fn recurring_charges_match_the_ones_php_presents(app: Application) -> laravel::Result<()> {
    let scenarios: Vec<Value> = serde_json::from_str(include_str!("fixtures/forecast-recurring-by-php.json"))?;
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

            let mut panel = recurring::present(&user, space_id).await?;
            // Recorded before charges could be dismissed: `recurring_charges.rs` covers those until
            // the detector's changes are ported and this is recorded again.
            assert_eq!(panel["dismissed"], serde_json::json!([]));
            panel.as_object_mut().expect("the panel").remove("dismissed");
            if let Some(difference) = first_difference("panel", &panel, &expected["panel"]) {
                mismatches.push(format!("{label}: {difference}"));
            }
            for wanted in expected["histories"].as_array().expect("histories") {
                let key = wanted["key"].as_str().expect("a key");
                let Some(charge) = recurring::find(&user, space_id, key).await? else {
                    mismatches.push(format!("{label}: no charge {key}"));
                    continue;
                };
                let history = recurring::history_of(&user, &charge).await?;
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

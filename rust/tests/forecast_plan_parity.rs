//! `ForecastPlanBuilder` against PHP: the plans `fixtures/forecast-plans-by-php.php` built from
//! random users' rows, rebuilt here from the same rows.

use app::models::User;
use app::services::forecast::plan::{self, ForecastPlan};
use laravel::db;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::civil::Date;
use serde_json::{Map, Value, json};

/// The plan in the shape the fixture records it, an empty map as PHP's empty array.
fn recorded(plan: &ForecastPlan) -> Value {
    let map_or_list = |map: Map<String, Value>| if map.is_empty() { json!([]) } else { Value::Object(map) };

    json!({
        "input": plan.input,
        "categoryEstimates": plan.category_estimates,
        "transferEstimates": plan.transfer_estimates.iter().map(|estimate| json!({
            "fromAccountId": estimate.from_account_id,
            "toAccountId": estimate.to_account_id,
            "fromAccountName": estimate.from_account_name,
            "toAccountName": estimate.to_account_name,
            "month": estimate.month,
            "amount": estimate.amount,
            "planned": estimate.planned,
            "moved": estimate.moved,
            "date": estimate.date,
        })).collect::<Vec<_>>(),
        "trends": map_or_list(plan.trends.iter().map(|(id, trend)| (id.to_string(), json!(trend))).collect()),
        "items": plan.items.iter().map(|line| line.item.id).collect::<Vec<_>>(),
        "names": map_or_list(plan.occurrence_names().into_iter().map(|(id, name)| (id, json!(name))).collect()),
    })
}

/// Replays every scenario: its rows inserted as PHP left them, then each plan PHP built from them.
#[laravel::test]
async fn forecast_plans_match_the_ones_php_builds(_app: Application) -> laravel::Result<()> {
    let scenarios: Vec<Value> = serde_json::from_str(include_str!("fixtures/forecast-plans-by-php.json"))?;
    let mut compared = 0;
    let mut mismatches = Vec::new();

    for (index, scenario) in scenarios.iter().enumerate() {
        let mut sql = String::from("SET FOREIGN_KEY_CHECKS=0;");
        for statement in scenario["sql"].as_array().expect("inserts") {
            sql.push_str(statement.as_str().expect("an insert"));
            sql.push(';');
        }
        sql.push_str("SET FOREIGN_KEY_CHECKS=1;");
        db::default_connection()?
            .query(db::AssertSqlSafe(sql))
            .unprepared()
            .await?;

        let user_id: Uuid = scenario["user"].as_str().expect("a user").parse()?;
        let space_id: Uuid = scenario["space"].as_str().expect("a space").parse()?;
        let user = User::find(user_id).await?.expect("the user");

        for expected in scenario["plans"].as_array().expect("plans") {
            let start: Date = expected["start"].as_str().expect("a start").parse()?;
            let horizon = i32::try_from(expected["horizon"].as_i64().expect("a horizon")).expect("a few months");
            let account_ids: Option<Vec<Uuid>> = expected["accountIds"].as_array().map(|ids| {
                ids.iter()
                    .map(|id| id.as_str().expect("an id").parse().expect("a uuid"))
                    .collect()
            });
            let built = plan::build(&user, space_id, account_ids.as_deref(), horizon, start).await?;
            let actual = recorded(&built);
            compared += 1;

            for key in [
                "input",
                "categoryEstimates",
                "transferEstimates",
                "trends",
                "items",
                "names",
            ] {
                if actual[key] != expected["plan"][key] {
                    mismatches.push(format!(
                        "scenario {index}, {start} over {horizon}, {:?}: {key}\n  rust {}\n  php  {}",
                        account_ids, actual[key], expected["plan"][key]
                    ));
                }
            }
        }
    }

    assert!(compared > 90, "only {compared} plans compared");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );

    Ok(())
}

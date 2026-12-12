//! The forecast matcher and month snapshots against PHP: the steps
//! `fixtures/forecast-matching-by-php.php` took on random users' payments, taken again here from the
//! same rows, each step's result and the matches table at the end compared, and the snapshots PHP
//! froze frozen again.

use app::models::concerns::SoftDeletes;
use app::models::{ForecastItem, ForecastMatch, Transaction, User};
use app::services::automation_rules::EagerLoads;
use app::services::forecast::matcher::{self, ForecastMatcher};
use app::services::forecast::snapshots;
use laravel::db;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};
use support::{first_difference, replay};

mod support;

fn uuid(value: &Value) -> Uuid {
    value.as_str().expect("an id").parse().expect("a uuid")
}

fn shape(found: Option<&ForecastMatch>) -> Value {
    found.map_or(Value::Null, |found| {
        json!({
            "item": found.forecast_item_id,
            "occurrence": found.occurrence_date,
            "by": found.matched_by,
            "deviation": found.deviation,
        })
    })
}

/// Writes an edit PHP made without events.
async fn edit(id: Uuid, changes: &Value) -> laravel::Result<()> {
    let sets: Vec<String> = changes
        .as_object()
        .expect("changes")
        .iter()
        .map(|(column, value)| {
            let text = value.as_str().map_or_else(|| value.to_string(), str::to_owned);
            format!("`{column}` = '{}'", text.replace('\'', "''"))
        })
        .collect();
    let sql = format!("UPDATE transactions SET {} WHERE id = '{id}'", sets.join(", "));
    db::default_connection()?
        .query(db::AssertSqlSafe(sql))
        .unprepared()
        .await?;

    Ok(())
}

async fn table(user_id: Uuid) -> laravel::Result<Value> {
    let items: Vec<Uuid> = ForecastItem::query()
        .filter(ForecastItem::user_id.eq(user_id))
        .pluck(ForecastItem::id)
        .await?;
    let rows = ForecastMatch::query()
        .filter(ForecastMatch::forecast_item_id.is_in(items))
        .order_by(ForecastMatch::transaction_id)
        .get()
        .await?;

    Ok(rows
        .iter()
        .map(|row| {
            json!({
                "item": row.forecast_item_id,
                "occurrence": row.occurrence_date,
                "transaction": row.transaction_id,
                "by": row.matched_by,
                "deviation": row.deviation,
            })
        })
        .collect())
}

#[laravel::test]
async fn matches_and_snapshots_are_the_ones_php_makes(app: Application) -> laravel::Result<()> {
    let scenarios: Vec<Value> = serde_json::from_str(include_str!("fixtures/forecast-matching-by-php.json"))?;
    let (mut steps, mut mismatches) = (0, Vec::new());

    for (index, scenario) in scenarios.iter().enumerate() {
        replay(&scenario["sql"]).await?;
        let user_id = uuid(&scenario["user"]);
        let space_id = uuid(&scenario["space"]);

        for (number, step) in scenario["steps"].as_array().expect("steps").iter().enumerate() {
            steps += 1;
            let label = format!("scenario {index}, step {number} ({})", step["op"]);
            let result = match step["op"].as_str().expect("an op") {
                "match" => shape(ForecastMatcher::default().rematch(uuid(&step["id"])).await?.as_ref()),
                "edit" => {
                    edit(uuid(&step["id"]), &step["changes"]).await?;
                    shape(ForecastMatcher::default().rematch(uuid(&step["id"])).await?.as_ref())
                }
                "batch" => {
                    let ids: Vec<Uuid> = step["ids"].as_array().expect("ids").iter().map(uuid).collect();
                    let batch = EagerLoads::ALL
                        .on(Transaction::query().filter(Transaction::id.is_in(ids) & Transaction::not_deleted()))
                        .order_by(Transaction::id)
                        .get()
                        .await?;
                    json!(ForecastMatcher::default().match_unmatched(&batch).await?)
                }
                _ => {
                    matcher::unmatch(uuid(&step["id"])).await?;
                    Value::Null
                }
            };
            if let Some(difference) = first_difference(&label, &result, &step["result"]) {
                mismatches.push(difference);
            }
        }
        if let Some(difference) = first_difference(
            &format!("scenario {index} matches"),
            &table(user_id).await?,
            &scenario["matches"],
        ) {
            mismatches.push(difference);
        }

        let user = User::find(user_id).await?.expect("the user");
        for expected in scenario["snapshots"].as_array().expect("snapshots") {
            let month = expected["month"].as_str().expect("a month").parse()?;
            let snapshot = snapshots::freeze(&user, space_id, month).await?;
            let label = format!("scenario {index} snapshot {month}");
            if let Some(difference) = first_difference(&label, &snapshot.payload, &expected["payload"]) {
                mismatches.push(difference);
            }
        }
        app.travel_to(scenario["now"].as_str().expect("an instant").parse::<Timestamp>()?);
        let mut current: Vec<Value> = snapshots::freeze_current_month(&user)
            .await?
            .into_iter()
            .map(|snapshot| json!({ "space": snapshot.space_id, "month": snapshot.month, "payload": snapshot.payload }))
            .collect();
        current.sort_by_key(|snapshot| snapshot["space"].as_str().unwrap_or_default().to_owned());
        if let Some(difference) = first_difference(
            &format!("scenario {index} current"),
            &json!(current),
            &scenario["current"],
        ) {
            mismatches.push(difference);
        }
    }

    assert!(steps >= 500, "only {steps} steps compared");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );

    Ok(())
}

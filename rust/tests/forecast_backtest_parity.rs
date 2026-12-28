//! The forecast backtester against PHP's, over random users: the observations of each space (the
//! forecast, the flat balance and the net-flow baseline next to what happened) at several "today"
//! dates, and the aggregate rows over them. `fixtures/forecast-backtest.json` recorded PHP's.

use crate::support::{first_difference, replay};
use app::models::User;
use app::services::forecast::backtest::observer::{cutoffs, observe};
use app::services::forecast::backtest::report::{Report, Row};
use app::services::forecast::backtest::{Observation, series};
use app::services::forecast::calendar::month_start;
use app::services::forecast::plan::space_ids;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::civil::Date;
use serde_json::{Value, json};

fn shape(observation: &Observation) -> Value {
    json!({
        "series": observation.series, "horizon": observation.horizon, "forecast": observation.forecast,
        "actual": observation.actual, "band": observation.band, "floor": observation.floor,
    })
}

fn row(row: &Row) -> Value {
    json!({
        "series": row.series, "horizon": row.horizon, "count": row.count, "medianError": row.median_error,
        "p10": row.p10, "p90": row.p90, "insideBand": row.inside_band, "weightedError": row.weighted_error,
        "above": row.above, "bandFor80": row.band_for_80,
    })
}

/// Floats compare to 11 significant digits: the JSON parser reads the last digit of a float with
/// an error of one unit, so PHP's own figure may not come back as printed, nor round the same way.
fn normalised(value: Value) -> Value {
    match value {
        Value::Number(number) => {
            #[allow(clippy::cast_precision_loss, reason = "figures are far below 2^53")]
            let float = number.as_f64().unwrap_or_default();

            json!(format!("{float:.10e}"))
        }
        Value::Array(items) => Value::Array(items.into_iter().map(normalised).collect()),
        Value::Object(map) => Value::Object(map.into_iter().map(|(key, item)| (key, normalised(item))).collect()),
        other => other,
    }
}

fn sorted(mut values: Vec<Value>) -> Vec<Value> {
    values.sort_by_key(ToString::to_string);

    values
}

#[laravel::test]
async fn observations_and_rows_are_the_recorded_ones(_app: Application) -> laravel::Result<()> {
    let scenarios: Vec<Value> = serde_json::from_str(include_str!("fixtures/forecast-backtest.json"))?;
    let (mut observed, mut runs, mut mismatches) = (0, 0, Vec::new());

    for (index, scenario) in scenarios.iter().enumerate() {
        replay(&scenario["sql"]).await?;
        let user_id: Uuid = scenario["user"].as_str().expect("a user").parse().expect("a uuid");
        let user = User::find(user_id).await?.expect("the user");

        for (number, run) in scenario["runs"].as_array().expect("runs").iter().enumerate() {
            runs += 1;
            let label = format!("scenario {index}, run {number}");
            let today: Date = run["today"].as_str().expect("a day").parse()?;
            let per_horizon = i32::try_from(run["perHorizon"].as_i64().expect("a count"))?;
            let cutoffs = cutoffs(today, per_horizon);
            let actuals_end = month_start(today, 0).yesterday()?;

            let mut observations = Vec::new();
            for space in space_ids(user.id).await? {
                observations.extend(observe(&user, space, &cutoffs, actuals_end).await?);
            }
            observed += observations.len();
            let mut report = Report::default();
            report.add(observations.clone());

            let rust = sorted(observations.iter().map(shape).collect());
            let recorded = sorted(run["observations"].as_array().expect("observations").clone());
            let mut check = |what: &str, rust: Value, recorded: &Value| {
                if let Some(difference) = first_difference(
                    &format!("{label} {what}"),
                    &normalised(rust),
                    &normalised(recorded.clone()),
                ) {
                    mismatches.push(difference);
                }
            };
            check("observations", json!(rust), &json!(recorded));
            check(
                "balances",
                json!(report.rows(&series::BALANCES, 1).iter().map(row).collect::<Vec<_>>()),
                &run["balances"],
            );
            check(
                "flows",
                json!(report.rows(&series::FLOWS, 1).iter().map(row).collect::<Vec<_>>()),
                &run["flows"],
            );
        }
    }

    assert!(observed >= 1_000, "only {observed} observations compared");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.iter().take(30).cloned().collect::<Vec<_>>().join("\n")
    );
    println!("{runs} runs, {observed} observations, 0 mismatches");

    Ok(())
}

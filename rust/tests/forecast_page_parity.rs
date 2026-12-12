//! `ForecastPresenter` against PHP: the pages `fixtures/forecast-pages-by-php.php` presented from
//! random users' rows, presented here again from the same rows at the same instants.

use app::models::User;
use app::services::forecast::presenter;
use laravel::db;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

fn app_with_subscriptions() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .create()
}

/// The first place two values differ, as a path.
fn first_difference(path: &str, rust: &Value, php: &Value) -> Option<String> {
    match (rust, php) {
        (Value::Object(rust), Value::Object(php)) => {
            for key in rust.keys().chain(php.keys()) {
                let (left, right) = (
                    rust.get(key).unwrap_or(&Value::Null),
                    php.get(key).unwrap_or(&Value::Null),
                );
                if rust.contains_key(key) != php.contains_key(key) {
                    return Some(format!(
                        "{path}.{key}: only in {}",
                        if rust.contains_key(key) { "rust" } else { "php" }
                    ));
                }
                if let Some(found) = first_difference(&format!("{path}.{key}"), left, right) {
                    return Some(found);
                }
            }
            None
        }
        (Value::Array(rust), Value::Array(php)) if rust.len() == php.len() => rust
            .iter()
            .zip(php)
            .enumerate()
            .find_map(|(index, (left, right))| first_difference(&format!("{path}[{index}]"), left, right)),
        _ if rust == php => None,
        _ => {
            let shown = |value: &Value| value.to_string().chars().take(300).collect::<String>();
            Some(format!("{path}: rust {} php {}", shown(rust), shown(php)))
        }
    }
}

/// Replays every scenario: its rows inserted as PHP left them, then each page PHP presented.
#[laravel::test(app = app_with_subscriptions)]
async fn forecast_pages_match_the_ones_php_presents(app: Application) -> laravel::Result<()> {
    let scenarios: Vec<Value> = serde_json::from_str(include_str!("fixtures/forecast-pages-by-php.json"))?;
    let mut compared = 0;
    let mut mismatches = Vec::new();

    for (index, scenario) in scenarios.iter().enumerate() {
        // Rates are shared by every user: each scenario brings its own.
        let mut sql = String::from("SET FOREIGN_KEY_CHECKS=0;DELETE FROM exchange_rates;");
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

        for expected in scenario["pages"].as_array().expect("pages") {
            app.travel_to(expected["now"].as_str().expect("an instant").parse::<Timestamp>()?);
            let user = User::find(user_id).await?.expect("the user");
            let account = expected["account"].as_str();
            let horizon = i32::try_from(expected["horizon"].as_i64().expect("a horizon")).expect("a few months");
            let label = format!("scenario {index}, {} {account:?} over {horizon}", expected["now"]);
            compared += 1;

            match (
                presenter::present(&user, space_id, account, horizon).await,
                expected["page"].get("status"),
            ) {
                (Err(error), Some(status)) if Some(u64::from(error.status().as_u16())) == status.as_u64() => {}
                (Err(error), _) => mismatches.push(format!("{label}: rust failed with {error:?}")),
                (Ok(_), Some(status)) => mismatches.push(format!("{label}: rust presented, php answered {status}")),
                (Ok(page), None) => {
                    let actual = serde_json::json!({
                        "forecast": page.forecast,
                        "projectionInput": page.projection_input,
                    });
                    if let Some(difference) = first_difference("", &actual, &expected["page"]) {
                        mismatches.push(format!("{label}: {difference}"));
                    }
                }
            }
        }
    }

    assert!(compared > 150, "only {compared} pages compared");
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );

    Ok(())
}

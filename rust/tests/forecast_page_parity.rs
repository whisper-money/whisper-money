//! The forecast page's props: the pages `fixtures/forecast-pages.json` presented from random users'
//! rows, presented here again from the same rows at the same instants.

use crate::support::{first_difference, replay};
use app::models::User;
use app::services::forecast::presenter;
use laravel::http::client as http;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;

fn app_with_subscriptions() -> Application {
    app::testing::configure()
        .with_env("SUBSCRIPTIONS_ENABLED", "true")
        .create()
}

/// Replays every scenario: its recorded rows inserted, then each recorded page.
#[laravel::test(app = app_with_subscriptions)]
async fn forecast_pages_match_the_recorded_ones(app: Application) -> laravel::Result<()> {
    // Recorded with no rates but the stored ones: the real API gains a release every day.
    let _rates = http::fake().with("*", http::response().status(404));
    let scenarios: Vec<Value> = serde_json::from_str(include_str!("fixtures/forecast-pages.json"))?;
    let mut compared = 0;
    let mut mismatches = Vec::new();

    for (index, scenario) in scenarios.iter().enumerate() {
        replay(&scenario["sql"]).await?;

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
                presenter::present(&user, space_id, account, horizon, &[]).await,
                expected["page"].get("status"),
            ) {
                (Err(error), Some(status)) if Some(u64::from(error.status().as_u16())) == status.as_u64() => {}
                (Err(error), _) => mismatches.push(format!("{label}: the app failed with {error:?}")),
                (Ok(_), Some(status)) => {
                    mismatches.push(format!("{label}: the app presented, the recording answered {status}"))
                }
                (Ok(page), None) => {
                    let actual = serde_json::json!({
                        "forecast": page.forecast,
                        "projectionInput": page.projection_input,
                        "simulation": page.simulation,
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

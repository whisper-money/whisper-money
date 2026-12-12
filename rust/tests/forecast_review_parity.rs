//! The forecast review, the yearly suggestions, the rest of the month on the cash-flow page and
//! the description fingerprints against PHP: what `fixtures/forecast-reviews-by-php.php` built
//! from random users' rows, built here again from the same rows at the same instants.

use app::models::User;
use app::services::description_tokenizer::stable_tokens;
use app::services::forecast::suggestions::{self, fingerprint};
use app::services::forecast::{rest_of_month, review};
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};
use support::{first_difference, replay};

mod support;

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/forecast-reviews-by-php.json")).expect("the fixture")
}

#[test]
fn descriptions_give_the_tokens_and_fingerprints_php_gives() {
    let fixture = fixture();
    let descriptions = fixture["descriptions"].as_array().expect("descriptions");
    let mut mismatches = Vec::new();

    for expected in descriptions {
        let description = expected["description"].as_str().expect("a description");
        let creditor = expected["creditor"].as_str();
        let actual = json!({
            "stableTokens": stable_tokens(description),
            "fingerprint": fingerprint(Some(description), creditor),
        });
        let wanted = json!({ "stableTokens": expected["stableTokens"], "fingerprint": expected["fingerprint"] });
        if let Some(difference) = first_difference("", &actual, &wanted) {
            mismatches.push(format!("{description:?} / {creditor:?}: {difference}"));
        }
    }

    assert!(descriptions.len() >= 400, "only {} descriptions", descriptions.len());
    assert!(
        mismatches.is_empty(),
        "{} mismatches:\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}

/// Replays every scenario: its rows inserted as PHP left them, then each day PHP built.
#[laravel::test]
async fn forecast_reviews_match_the_ones_php_presents(app: Application) -> laravel::Result<()> {
    let fixture = fixture();
    let mut compared = 0;
    let mut mismatches = Vec::new();

    for (index, scenario) in fixture["scenarios"].as_array().expect("scenarios").iter().enumerate() {
        replay(&scenario["sql"]).await?;
        let user_id: Uuid = scenario["user"].as_str().expect("a user").parse()?;
        let space_id: Uuid = scenario["space"].as_str().expect("a space").parse()?;

        for expected in scenario["days"].as_array().expect("days") {
            app.travel_to(expected["now"].as_str().expect("an instant").parse::<Timestamp>()?);
            let mut user = User::find(user_id).await?.expect("the user");
            let one: Option<Uuid> = expected["account"].as_str().map(str::parse).transpose()?;
            let today = user.local_today();
            let active_space = user.active_space().await?.id;
            compared += 1;

            let actual = json!({
                "suggestions": suggestions::for_user(user_id, space_id, today).await?,
                "review": review::present(&user, space_id, None).await?,
                "reviewOfOne": review::present(&user, space_id, one).await?,
                "restOfMonth": rest_of_month::for_user(&user, active_space).await?,
            });
            let wanted = json!({
                "suggestions": expected["suggestions"],
                "review": expected["review"],
                "reviewOfOne": expected["reviewOfOne"],
                "restOfMonth": expected["restOfMonth"],
            });
            if let Some(difference) = first_difference("", &actual, &wanted) {
                mismatches.push(format!("scenario {index}, {}: {difference}", expected["now"]));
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

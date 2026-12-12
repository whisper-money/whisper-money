//! `GET /forecast` (`ForecastController@index`, `ShowForecastRequest`): behind its flag, the page
//! with its review prompt, the count deferred and the review only when asked for.

use app::features;
use app::models::{Account, User};
use laravel::model::create;
use laravel::testing::prelude::*;
use serde_json::json;

async fn forecast_user() -> laravel::Result<User> {
    let user = User::factory().onboarded().create().await?;
    user.features().activate(features::forecast).await?;
    create!(Account::factory() { user_id: user.id }).await?;

    Ok(user)
}

#[laravel::test]
async fn the_page_is_a_404_without_the_forecast_flag(app: Application) -> laravel::Result<()> {
    let user = User::factory().onboarded().create().await?;

    app.get("/forecast").acting_as(&user).await.assert_not_found();

    Ok(())
}

#[laravel::test]
async fn the_page_defers_the_count_and_leaves_the_review_out_until_asked(app: Application) -> laravel::Result<()> {
    let user = forecast_user().await?;

    app.get("/forecast?horizon=06")
        .acting_as(&user)
        .await
        .assert_ok()
        .assert_inertia()
        .component("forecast/index")
        .equals("reviewPrompt", json!({ "hasLines": false, "reviewed": false }))
        .equals("forecast.horizon", 6)
        .missing("review")
        .deferred("default", &["newSuggestionCount"]);

    app.get("/forecast")
        .acting_as(&user)
        .header("x-inertia", "true")
        .header("x-inertia-partial-component", "forecast/index")
        .header("x-inertia-partial-data", "review,newSuggestionCount")
        .await
        .assert_ok()
        .assert_inertia()
        .equals("newSuggestionCount", 0)
        .equals("review.accountId", json!(null))
        .equals("review.annual", json!([]));

    Ok(())
}

#[laravel::test]
async fn someone_elses_account_is_a_404(app: Application) -> laravel::Result<()> {
    let user = forecast_user().await?;
    let stranger = User::factory().onboarded().create().await?;
    let theirs = create!(Account::factory() { user_id: stranger.id }).await?;

    app.get(format!("/forecast?account={}", theirs.id))
        .acting_as(&user)
        .await
        .assert_not_found();

    Ok(())
}

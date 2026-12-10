//! "Not now" on the categorize prompt: `POST /progress/uncategorized/snooze`.

use app::models::User;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;

/// Ports the snooze half of `AchievementChallengesTest`'s "stops asking for three days once the
/// reader says not now": the prompt's other half is the dashboard's.
#[laravel::test]
async fn it_snoozes_the_prompt_for_three_days(app: Application) -> laravel::Result<()> {
    app.travel_to("2026-12-10T09:30:15.654321Z".parse::<Timestamp>()?);
    let user = User::factory().onboarded().create().await?;

    app.post("/progress/uncategorized/snooze")
        .acting_as(&user)
        .header("Accept", "application/json")
        .await
        .assert_ok()
        .assert_json_path("snoozed_until", "2026-12-13T09:30:15+00:00");

    let user = User::find(user.id).await?.expect("the user");
    assert_eq!(
        user.uncategorized_prompt_snoozed_until,
        Some("2026-12-13T09:30:15Z".parse::<Timestamp>()?)
    );

    Ok(())
}

/// Outside the paywall but behind the onboarding, as the app shell that draws the prompt is.
#[laravel::test]
async fn it_needs_an_onboarded_user(app: Application) -> laravel::Result<()> {
    let user = User::factory().not_onboarded().create().await?;

    app.post("/progress/uncategorized/snooze")
        .acting_as(&user)
        .await
        .assert_redirect();
    app.post("/progress/uncategorized/snooze").await.assert_redirect();

    let user = User::find(user.id).await?.expect("the user");
    assert_eq!(user.uncategorized_prompt_snoozed_until, None);

    Ok(())
}

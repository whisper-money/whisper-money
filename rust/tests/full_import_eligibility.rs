//! Who may start a full import from another app, ported from the in-process tests of
//! `tests/Feature/FullImport/FullImportEligibilityTest.php` and `FullImportKillSwitchTest.php`.

use app::config::accounts::Accounts;
use app::models::User;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};

fn import_switched_off() -> Application {
    app::testing::configure()
        .with_env("FULL_IMPORT_ENABLED", "false")
        .create()
}

/// Onboarded that many days ago, to the second, as PHP writes the date.
async fn onboarded(days_ago: Option<i64>) -> laravel::Result<User> {
    let now = Timestamp::from_second(laravel::now().timestamp().as_second())?;
    let onboarded_at: Option<Timestamp> = days_ago.map(|days| now - (days * 24).hours());

    create!(User::factory() { onboarded_at, locale: Some("en".to_owned()) }).await
}

#[laravel::test]
async fn full_import_is_open_while_onboarding_and_for_the_first_15_days_after_it(
    _app: Application,
) -> laravel::Result<()> {
    let accounts = Accounts::current().await?;
    for (days_ago, eligible) in [
        (None, true),
        (Some(0), true),
        (Some(14), true),
        (Some(15), false),
        (Some(40), false),
    ] {
        let user = onboarded(days_ago).await?;

        assert_eq!(
            user.can_use_full_import(&accounts).await?,
            eligible,
            "onboarded {days_ago:?} days ago"
        );
    }

    Ok(())
}

#[laravel::test(app = import_switched_off)]
async fn full_import_switch_closes_it_during_onboarding_too() -> laravel::Result<()> {
    let user = onboarded(None).await?;

    assert!(!user.can_use_full_import(&Accounts::current().await?).await?);

    Ok(())
}

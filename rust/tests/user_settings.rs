//! `App\Models\UserSetting` and the `ChartColorScheme` it stores.

use app::enums::ChartColorScheme;
use app::models::{User, UserSetting};
use laravel::db::{self, col};
use laravel::model::create;
use laravel::testing::prelude::*;

#[laravel::test]
async fn user_settings_store_the_chart_color_scheme_as_php_does(_app: Application) -> laravel::Result<()> {
    let setting = UserSetting::factory()
        .with_scheme(ChartColorScheme::Pink)
        .create()
        .await?;

    let stored: Option<String> = db::table("user_settings")
        .filter(col("id").eq(setting.id))
        .value("chart_color_scheme")
        .await?;
    assert_eq!(stored.as_deref(), Some("pink"));
    assert_eq!(serde_json::to_value(&setting)?["chart_color_scheme"], "pink");

    Ok(())
}

#[laravel::test]
async fn user_settings_take_the_php_factory_defaults(_app: Application) -> laravel::Result<()> {
    let setting = UserSetting::factory().create().await?;

    assert_eq!(setting.chart_color_scheme, ChartColorScheme::Colorful);
    assert!(setting.include_loans_in_net_worth_chart);
    assert!(setting.include_real_estate_in_net_worth_chart);
    assert!(!setting.budget_notify_on_new_transaction);
    assert!(setting.notify_marketing);

    let mut user = User::find(setting.user_id).await?.unwrap();
    user.load(User::setting).await?;
    assert_eq!(user.setting.as_ref().map(|loaded| loaded.id), Some(setting.id));

    Ok(())
}

/// Each settings form writes only its own columns, so the rest of a new row takes the database
/// defaults: the per-transaction budget email off, the limit ones on.
#[laravel::test]
async fn a_settings_row_created_without_the_budget_columns_leaves_the_per_transaction_default_off(
    _app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let setting = UserSetting::update_or_create(
        UserSetting::user_id.eq(user.id),
        create!(UserSetting {
            notify_on_bank_transactions_synced: true,
            ..
        }),
    )
    .await?;

    let setting = UserSetting::find(setting.id).await?.expect("the setting");
    assert!(!setting.budget_notify_on_new_transaction);
    assert!(setting.budget_notify_on_close_to_limit);
    assert!(setting.budget_notify_on_over_limit);

    Ok(())
}

#[laravel::test]
async fn every_email_toggle_defaults_to_on_without_a_settings_row(_app: Application) -> laravel::Result<()> {
    let mut user = User::factory().create().await?;
    user.load(User::setting).await?;

    assert!(user.setting.is_none());
    assert!(user.wants_bank_transactions_synced_email());
    assert!(user.wants_inactive_no_bank_email());
    assert!(user.wants_marketing_emails());

    Ok(())
}

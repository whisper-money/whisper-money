//! `App\Models\UserSetting` and the `ChartColorScheme` it stores.

use app::enums::ChartColorScheme;
use app::models::{User, UserSetting};
use laravel::db::{self, col};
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

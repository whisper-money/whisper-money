//! The settings switches stored in `user_settings`: chart preferences and notification emails.

use app::models::{User, UserSetting};
use laravel::testing::prelude::*;

/// Laravel's `boolean` rule takes `"0"` and `"1"`, which a form body sends.
#[laravel::test]
async fn the_switches_take_the_form_values_of_a_boolean(app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;

    app.patch("/settings/net-worth-chart-loan-preference")
        .acting_as(&user)
        .form([("include_loans_in_net_worth_chart", "0")])
        .await
        .assert_redirect();
    app.patch("/settings/notifications")
        .acting_as(&user)
        .form([("notifications[marketing]", "0"), ("notifications[achievements]", "1")])
        .await
        .assert_redirect();

    let setting = UserSetting::first_where(UserSetting::user_id.eq(user.id))
        .await?
        .expect("the setting");
    assert!(!setting.include_loans_in_net_worth_chart);
    assert!(!setting.notify_marketing);
    assert!(setting.notify_achievements);

    Ok(())
}

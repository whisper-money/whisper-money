//! The forecast models' policies, ported from `tests/Feature/Forecast/ForecastPoliciesTest.php`:
//! only the owner views, updates and deletes a forecast row, whoever else shares their space.

use app::enums::AccountType;
use app::models::{
    Account, ForecastAccountSetting, ForecastAccountSettingPolicy, ForecastAlert, ForecastAlertPolicy,
    ForecastDismissal, ForecastDismissalPolicy, ForecastEstimateAdjustment, ForecastEstimateAdjustmentPolicy,
    ForecastExcludedTransaction, ForecastExcludedTransactionPolicy, ForecastItem, ForecastItemOverride,
    ForecastItemOverridePolicy, ForecastItemPolicy, ForecastItemVersion, ForecastItemVersionPolicy, ForecastMatch,
    ForecastMatchPolicy, ForecastSnapshot, ForecastSnapshotPolicy, Space, Transaction, User,
};
use laravel::model::{create, update};
use laravel::testing::prelude::*;

/// Whether `user` may view, update and delete the row, in that order.
macro_rules! abilities {
    ($user:expr, $policy:ident, $row:expr) => {
        (
            $user.can($policy::view, &$row).await?,
            $user.can($policy::update, &$row).await?,
            $user.can($policy::delete, &$row).await?,
        )
    };
}

/// `ownedForecastRows()`: every forecast model owned by `$owner`, checked by `$check`, which gets
/// the row's name and what each ability of `$user` says.
macro_rules! each_row {
    ($owner:expr, $user:expr, $check:expr) => {{
        let owner: &User = $owner;
        let user: &User = $user;
        let item = || create!(ForecastItem::factory() { user_id: owner.id });

        let row = item().await?;
        $check("item", abilities!(user, ForecastItemPolicy, row));
        let row = create!(ForecastItemVersion::factory() { forecast_item_id: item().await?.id }).await?;
        $check("item version", abilities!(user, ForecastItemVersionPolicy, row));
        let row = create!(ForecastItemOverride::factory() { forecast_item_id: item().await?.id }).await?;
        $check("item override", abilities!(user, ForecastItemOverridePolicy, row));
        let row = create!(ForecastMatch::factory() { forecast_item_id: item().await?.id }).await?;
        $check("match", abilities!(user, ForecastMatchPolicy, row));
        let row = create!(ForecastEstimateAdjustment::factory() { user_id: owner.id }).await?;
        $check("estimate adjustment", abilities!(user, ForecastEstimateAdjustmentPolicy, row));
        let row = create!(ForecastDismissal::factory() { user_id: owner.id }).await?;
        $check("dismissal", abilities!(user, ForecastDismissalPolicy, row));
        let row = create!(ForecastSnapshot::factory() { user_id: owner.id }).await?;
        $check("snapshot", abilities!(user, ForecastSnapshotPolicy, row));
        let row = create!(ForecastAlert::factory() { user_id: owner.id }).await?;
        $check("alert", abilities!(user, ForecastAlertPolicy, row));
        let account =
            create!(Account::factory() { user_id: owner.id, r#type: AccountType::Checking }).await?;
        let row = create!(ForecastAccountSetting::factory() { account_id: account.id }).await?;
        $check("account setting", abilities!(user, ForecastAccountSettingPolicy, row));
        let transaction = create!(Transaction::factory() { user_id: owner.id }).await?;
        let row = create!(ForecastExcludedTransaction::factory() { transaction_id: transaction.id }).await?;
        $check("excluded transaction", abilities!(user, ForecastExcludedTransactionPolicy, row));
    }};
}

#[laravel::test]
async fn it_lets_the_owner_view_update_and_delete_their_forecast_rows(_app: Application) -> laravel::Result<()> {
    let owner = create!(User::factory() {}).await?;

    each_row!(&owner, &owner, |name: &str, abilities: (bool, bool, bool)| {
        assert_eq!(abilities, (true, true, true), "{name}");
    });

    Ok(())
}

#[laravel::test]
async fn it_hides_a_forecast_row_from_another_member_of_the_same_shared_space(
    _app: Application,
) -> laravel::Result<()> {
    let mut owner = create!(User::factory() {}).await?;
    let mut member = create!(User::factory() {}).await?;
    let space = create!(Space::factory() { owner_id: owner.id }).await?;
    update!(owner {
        current_space_id: Some(space.id)
    })
    .await?;
    update!(member {
        current_space_id: Some(space.id)
    })
    .await?;

    each_row!(&owner, &member, |name: &str, abilities: (bool, bool, bool)| {
        assert_eq!(abilities, (false, false, false), "{name}");
    });

    Ok(())
}

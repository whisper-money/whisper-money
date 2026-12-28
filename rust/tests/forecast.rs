//! The forecast models (`App\Models\Forecast*`) and their enums.

use app::enums::{CategoryType, ForecastEstimateKind, ForecastFrequency};
use app::models::{
    Account, ForecastAccountSetting, ForecastAlert, ForecastDismissal, ForecastEstimateAdjustment,
    ForecastExcludedTransaction, ForecastItem, ForecastItemOverride, ForecastItemVersion, ForecastMatch,
    ForecastRecurringDrop, ForecastRecurringView, ForecastReviewCompletion, ForecastSnapshot, User,
};
use app::models::{
    ForecastAccountSettingPolicy, ForecastExcludedTransactionPolicy, ForecastItemPolicy, ForecastItemVersionPolicy,
};
use laravel::model::{create, update};
use laravel::testing::prelude::*;
use laravel::time::civil::date;

#[test]
fn forecast_frequency_steps_a_weekly_line_seven_days_at_a_time() {
    let occurrences: Vec<_> = [0, 1, 2, 10]
        .into_iter()
        .map(|period| ForecastFrequency::Weekly.occurrence(date(2026, 12, 24), period))
        .collect();

    assert_eq!(
        occurrences,
        [
            Some(date(2026, 12, 24)),
            Some(date(2026, 12, 31)),
            Some(date(2027, 1, 7)),
            Some(date(2027, 3, 4)),
        ]
    );
}

#[test]
fn forecast_frequency_steps_by_calendar_months_clamped_to_a_short_month() {
    for (frequency, second) in [
        (ForecastFrequency::Monthly, date(2027, 2, 28)),
        (ForecastFrequency::Bimonthly, date(2027, 3, 31)),
        (ForecastFrequency::Quarterly, date(2027, 4, 30)),
        (ForecastFrequency::Yearly, date(2028, 1, 31)),
    ] {
        assert_eq!(
            frequency.occurrence(date(2027, 1, 31), 1),
            Some(second),
            "{frequency:?}"
        );
    }
}

#[test]
fn forecast_frequency_has_no_next_occurrence_for_a_one_off_line() {
    assert_eq!(ForecastFrequency::Once.occurrence(date(2027, 1, 31), 1), None);
}

#[test]
fn forecast_frequency_counts_how_many_times_a_year_a_line_happens() {
    for (frequency, per_year) in [
        (ForecastFrequency::Weekly, Some(52)),
        (ForecastFrequency::Monthly, Some(12)),
        (ForecastFrequency::Bimonthly, Some(6)),
        (ForecastFrequency::Quarterly, Some(4)),
        (ForecastFrequency::Yearly, Some(1)),
        (ForecastFrequency::Once, None),
    ] {
        assert_eq!(frequency.per_year(), per_year, "{frequency:?}");
    }
}

#[test]
fn forecast_estimate_kind_follows_the_category_side() {
    assert_eq!(
        ForecastEstimateKind::for_category_type(Some(CategoryType::Income)),
        ForecastEstimateKind::Income
    );
    assert_eq!(
        ForecastEstimateKind::for_category_type(Some(CategoryType::Savings)),
        ForecastEstimateKind::Expense
    );
    assert_eq!(
        ForecastEstimateKind::for_category_type(None),
        ForecastEstimateKind::Expense
    );
}

#[laravel::test]
async fn forecast_models_are_created_from_their_factories(_app: Application) -> laravel::Result<()> {
    ForecastItem::factory().create().await?;
    ForecastItemVersion::factory().create().await?;
    ForecastItemOverride::factory().skipped().create().await?;
    ForecastEstimateAdjustment::factory().create().await?;
    ForecastMatch::factory().create().await?;
    ForecastExcludedTransaction::factory().create().await?;
    ForecastDismissal::factory().create().await?;
    ForecastSnapshot::factory().create().await?;
    ForecastAccountSetting::factory().create().await?;
    ForecastAlert::factory().soft().create().await?;
    ForecastRecurringDrop::factory().create().await?;
    ForecastRecurringView::factory().create().await?;
    ForecastReviewCompletion::factory().create().await?;

    Ok(())
}

#[laravel::test]
async fn forecast_rows_of_a_user_are_stamped_with_the_owners_current_space(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    // The personal space is provisioned after the insert: read the row back.
    let space_id = User::find(user.id).await?.unwrap().current_space_id;
    assert!(space_id.is_some());

    let stamped = [
        create!(ForecastItem::factory() { user_id: user.id }).await?.space_id,
        create!(ForecastEstimateAdjustment::factory() { user_id: user.id })
            .await?
            .space_id,
        create!(ForecastDismissal::factory() { user_id: user.id })
            .await?
            .space_id,
        create!(ForecastSnapshot::factory() { user_id: user.id })
            .await?
            .space_id,
        create!(ForecastAlert::factory() { user_id: user.id }).await?.space_id,
        create!(ForecastRecurringView::factory() { user_id: user.id })
            .await?
            .space_id,
    ];

    assert!(stamped.iter().all(|stamped| *stamped == space_id));

    Ok(())
}

#[laravel::test]
async fn forecast_lines_keep_their_accounts_on_the_owner(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let mut item = ForecastItem::factory().transfer(None).recycle(&user).create().await?;
    item.load((ForecastItem::account, ForecastItem::destination_account))
        .await?;

    assert_eq!(item.account.user_id, user.id);
    assert_eq!(item.destination_account.as_ref().unwrap().user_id, user.id);
    assert!(item.is_transfer());

    let external = create!(ForecastItem::factory() { destination_external: true }).await?;
    assert!(external.is_transfer() && external.destination_account_id.is_none());

    let json = serde_json::to_value(&item)?;
    assert!(json.get("space_id").is_none());
    assert_eq!(json["anchor_date"].as_str().unwrap().len(), 10, "a bare Y-m-d date");

    Ok(())
}

fn keys(json: &serde_json::Value) -> Vec<&str> {
    json.as_object().unwrap().keys().map(String::as_str).collect()
}

#[laravel::test]
async fn forecast_rows_serialize_with_the_expected_keys(_app: Application) -> laravel::Result<()> {
    let alert = create!(ForecastAlert::factory() {
        lowest_on: Some(date(2027, 1, 12)),
        causes: Some(serde_json::json!([{"name": "Rent"}])),
    })
    .await?;
    // Read back: a factory hands its row over with the parents it created loaded.
    let alert = ForecastAlert::find(alert.id).await?.unwrap();
    let json = serde_json::to_value(&alert)?;
    assert_eq!(
        keys(&json),
        [
            "id",
            "user_id",
            "account_id",
            "month",
            "level",
            "first_seen_at",
            "notified_at",
            "resolved_at",
            "created_at",
            "updated_at",
            "lowest_balance",
            "lowest_on",
            "causes",
            "snoozed_until",
        ]
    );
    assert_eq!(json["lowest_on"], "2027-01-12");
    assert_eq!(json["causes"][0]["name"], "Rent");
    assert!(json["first_seen_at"].as_str().unwrap().ends_with(".000000Z"));

    // Laravel's `array` cast decodes an empty object to a PHP array, which goes back out as `[]`.
    let snapshot = create!(ForecastSnapshot::factory() { payload: serde_json::json!({"accounts": {}}) }).await?;
    let json = serde_json::to_value(&snapshot)?;
    assert_eq!(json["payload"], serde_json::json!({"accounts": []}));
    assert_eq!(json["month"].as_str().unwrap().len(), 10);

    let view = ForecastRecurringView::factory().create().await?;
    let view = ForecastRecurringView::find(view.id).await?.unwrap();
    assert_eq!(
        keys(&serde_json::to_value(&view)?),
        ["id", "user_id", "charge_key", "seen_at"]
    );
    assert_eq!(view.charge_key.len(), 40);

    Ok(())
}

#[laravel::test]
async fn forecast_line_versions_load_earliest_first(_app: Application) -> laravel::Result<()> {
    let item = ForecastItem::factory().create().await?;
    for effective_from in [date(2027, 3, 1), date(2027, 1, 1), date(2027, 2, 1)] {
        create!(ForecastItemVersion::factory() { forecast_item_id: item.id, effective_from }).await?;
    }

    let item = ForecastItem::query()
        .with(ForecastItem::versions_by_date())
        .find_or_fail(item.id)
        .await?;
    let dates: Vec<_> = item.versions.iter().map(|version| version.effective_from).collect();

    assert_eq!(dates, [date(2027, 1, 1), date(2027, 2, 1), date(2027, 3, 1)]);
    assert_eq!(
        item.versions_in_order()
            .await?
            .iter()
            .map(|version| version.effective_from)
            .collect::<Vec<_>>(),
        dates
    );

    Ok(())
}

#[laravel::test]
async fn forecast_lines_take_one_override_and_one_version_per_date(_app: Application) -> laravel::Result<()> {
    let item = ForecastItem::factory().amount(-1000).create().await?;
    assert_eq!(item.versions_in_order().await?.len(), 1);

    create!(ForecastItemVersion::factory() { forecast_item_id: item.id, effective_from: date(2027, 2, 10) }).await?;
    let repeated =
        create!(ForecastItemVersion::factory() { forecast_item_id: item.id, effective_from: date(2027, 2, 10) }).await;
    assert!(repeated.is_err());

    create!(ForecastItemOverride::factory() { forecast_item_id: item.id, occurrence_date: date(2027, 2, 10) }).await?;
    let repeated =
        create!(ForecastItemOverride::factory() { forecast_item_id: item.id, occurrence_date: date(2027, 2, 10) })
            .await;
    assert!(repeated.is_err());

    Ok(())
}

#[laravel::test]
async fn forecast_matches_pay_each_transaction_into_one_occurrence(_app: Application) -> laravel::Result<()> {
    let first = ForecastMatch::factory().create().await?;

    let again = create!(ForecastMatch::factory() { transaction_id: first.transaction_id }).await;

    assert!(again.is_err());

    Ok(())
}

#[laravel::test]
async fn forecast_alerts_are_one_per_account_and_month(_app: Application) -> laravel::Result<()> {
    let alert = ForecastAlert::factory().create().await?;
    assert_eq!(
        alert.key(),
        format!("{}|{}", alert.account_id, alert.month.strftime("%Y-%m"))
    );

    let again = create!(ForecastAlert::factory().soft() {
        user_id: alert.user_id,
        account_id: alert.account_id,
        month: alert.month,
    })
    .await;

    assert!(again.is_err());

    Ok(())
}

#[laravel::test]
async fn deleting_an_account_removes_its_forecast_rows_and_frees_transfers_into_it(
    _app: Application,
) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let item = ForecastItem::factory().transfer(None).recycle(&user).create().await?;
    let destination_id = item.destination_account_id.unwrap();
    create!(ForecastAccountSetting::factory() { account_id: item.account_id }).await?;

    Account::find(item.account_id).await?.unwrap().delete().await?;
    let transfer_in = create!(ForecastItem::factory() { destination_account_id: Some(destination_id) })
        .recycle(&user)
        .await?;
    Account::find(destination_id).await?.unwrap().delete().await?;

    assert!(ForecastItem::find(item.id).await?.is_none());
    assert_eq!(ForecastAccountSetting::query().count().await?, 0);
    let transfer_in = ForecastItem::find(transfer_in.id).await?.unwrap();
    assert_eq!(transfer_in.destination_account_id, None);

    Ok(())
}

#[laravel::test]
async fn forecast_projecting_lines_leave_out_archived_and_detected_ones(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let manual = ForecastItem::factory().recycle(&user).create().await?;
    ForecastItem::factory().archived().recycle(&user).create().await?;
    ForecastItem::factory().detected().recycle(&user).create().await?;
    let suggested = ForecastItem::factory().suggested().recycle(&user).create().await?;

    let mut projecting: Vec<_> = ForecastItem::query()
        .filter(ForecastItem::projecting())
        .get()
        .await?
        .into_iter()
        .map(|item| item.id)
        .collect();
    projecting.sort();
    let mut expected = vec![manual.id, suggested.id];
    expected.sort();

    assert_eq!(projecting, expected);

    let several = create!(ForecastItem::factory() {
        match_rules_json: Some(serde_json::json!({"or": [{"description": "rent"}]})),
    })
    .await?;
    assert!(several.takes_several_payments());
    assert!(!manual.takes_several_payments());

    Ok(())
}

#[laravel::test]
async fn a_forecast_row_is_seen_changed_and_deleted_by_its_owner_alone(_app: Application) -> laravel::Result<()> {
    let item = ForecastItem::factory().create().await?;
    let owner = User::find(item.user_id).await?.unwrap();
    let stranger = User::factory().create().await?;

    assert!(owner.can(ForecastItemPolicy::view, &item).await?);
    assert!(owner.can(ForecastItemPolicy::update, &item).await?);
    assert!(owner.can(ForecastItemPolicy::delete, &item).await?);
    assert!(!stranger.can(ForecastItemPolicy::view, &item).await?);
    assert!(!stranger.can(ForecastItemPolicy::update, &item).await?);
    assert!(!stranger.can(ForecastItemPolicy::delete, &item).await?);

    // `HandlesForecastOwnership` lets anyone list and create.
    assert!(stranger.can(ForecastItemPolicy::view_any, ()).await?);
    assert!(stranger.can(ForecastItemPolicy::create, ()).await?);

    Ok(())
}

#[laravel::test]
async fn a_forecast_row_hanging_off_a_parent_belongs_to_the_parent_s_owner(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let stranger = User::factory().create().await?;

    let item = create!(ForecastItem::factory() { user_id: user.id }).await?;
    let version = create!(ForecastItemVersion::factory() { forecast_item_id: item.id }).await?;
    assert!(user.can(ForecastItemVersionPolicy::update, &version).await?);
    assert!(!stranger.can(ForecastItemVersionPolicy::update, &version).await?);

    let account = create!(Account::factory() { user_id: user.id }).await?;
    let setting = create!(ForecastAccountSetting::factory() { account_id: account.id }).await?;
    assert!(user.can(ForecastAccountSettingPolicy::view, &setting).await?);
    assert!(!stranger.can(ForecastAccountSettingPolicy::view, &setting).await?);

    let excluded = ForecastExcludedTransaction::factory().recycle(&user).create().await?;
    assert!(user.can(ForecastExcludedTransactionPolicy::delete, &excluded).await?);
    assert!(
        !stranger
            .can(ForecastExcludedTransactionPolicy::delete, &excluded)
            .await?
    );

    Ok(())
}

#[laravel::test]
async fn a_forecast_row_whose_parent_is_trashed_has_no_owner(_app: Application) -> laravel::Result<()> {
    let mut item = ForecastItem::factory().create().await?;
    let owner = User::find(item.user_id).await?.unwrap();
    let version = create!(ForecastItemVersion::factory() { forecast_item_id: item.id }).await?;

    let now = laravel::now().timestamp();
    update!(item { deleted_at: now }).await?;

    assert!(!owner.can(ForecastItemVersionPolicy::view, &version).await?);
    assert!(!owner.can(ForecastItemVersionPolicy::update, &version).await?);

    Ok(())
}

#[laravel::test]
async fn it_reads_a_stored_line_into_the_expander_with_its_versions_and_overrides(
    _app: Application,
) -> laravel::Result<()> {
    use app::services::forecast::occurrences::{ExpandableItem, expand};

    let item = create!(ForecastItem::factory().frequency(ForecastFrequency::Monthly).amount(-1000) {
        anchor_date: date(2027, 1, 10),
        ends_on: Some(date(2027, 4, 10)),
    })
    .await?;
    create!(ForecastItemVersion::factory() {
        forecast_item_id: item.id,
        effective_from: date(2027, 3, 1),
        amount: -1500,
    })
    .await?;
    create!(ForecastItemOverride::factory().skipped() {
        forecast_item_id: item.id,
        occurrence_date: date(2027, 2, 10),
    })
    .await?;

    let stored = ForecastItem::query()
        .filter(ForecastItem::id.eq(item.id))
        .with((ForecastItem::versions_by_date(), ForecastItem::overrides))
        .first()
        .await?
        .expect("the line");
    let occurrences = expand(
        &[ExpandableItem::from_model(&stored)],
        date(2027, 1, 1),
        date(2027, 12, 31),
    );

    assert_eq!(
        occurrences
            .iter()
            .map(|occurrence| (
                occurrence.date.to_string(),
                occurrence.amount,
                occurrence.account_id.clone()
            ))
            .collect::<Vec<_>>(),
        [
            ("2027-01-10".to_owned(), -1000, item.account_id.to_string()),
            ("2027-03-10".to_owned(), -1500, item.account_id.to_string()),
            ("2027-04-10".to_owned(), -1500, item.account_id.to_string()),
        ]
    );

    Ok(())
}

#[laravel::test]
async fn it_treats_a_transfer_out_of_the_app_as_spend_of_its_account(_app: Application) -> laravel::Result<()> {
    use app::services::forecast::occurrences::ExpandableItem;

    let item = create!(ForecastItem::factory().amount(-20_000) { destination_external: true }).await?;

    let stored = ForecastItem::query()
        .filter(ForecastItem::id.eq(item.id))
        .with((ForecastItem::versions_by_date(), ForecastItem::overrides))
        .first()
        .await?
        .expect("the line");

    assert!(item.is_transfer());
    assert!(ExpandableItem::from_model(&stored).destination_account_id.is_none());

    Ok(())
}

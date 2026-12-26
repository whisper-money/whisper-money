//! `ForecastSpikeAnswers`, ported from `tests/Feature/Forecast/ForecastSpikeAnswersTest.php`.

use app::enums::{
    AccountType, CategoryType, ForecastConfidence, ForecastExclusionReason, ForecastFrequency, ForecastSpikeAnswer,
    ForecastSuggestionKind,
};
use app::models::{Account, Category, ForecastExcludedTransaction, ForecastItem, Transaction, User};
use app::services::forecast::spike_answers;
use laravel::model::create;
use laravel::testing::prelude::*;

struct World {
    account: Account,
    category: Category,
    spike: Transaction,
}

/// `beforeEach()`: a 1,200.00 charge in a category.
async fn world() -> laravel::Result<World> {
    let user = create!(User::factory() {}).await?;
    let account =
        create!(Account::factory() { user_id: user.id, r#type: AccountType::Checking, currency_code: "EUR" }).await?;
    let category = create!(Category::factory() { user_id: user.id, r#type: CategoryType::Expense }).await?;
    let spike = create!(Transaction::factory() {
        user_id: user.id,
        account_id: account.id,
        category_id: Some(category.id),
        description: "SEGURO HOGAR MAPFRE 2026",
        transaction_date: "2026-11-20".parse::<laravel::time::civil::Date>()?,
        amount: -120_000,
        currency_code: "EUR",
    })
    .await?;

    Ok(World {
        account,
        category,
        spike,
    })
}

#[laravel::test]
async fn it_leaves_a_one_off_out_of_the_estimate_once(_app: Application) -> laravel::Result<()> {
    let mut world = world().await?;

    assert!(
        spike_answers::answer(&mut world.spike, ForecastSpikeAnswer::OneOff)
            .await?
            .is_none()
    );
    assert!(
        spike_answers::answer(&mut world.spike, ForecastSpikeAnswer::OneOff)
            .await?
            .is_none()
    );

    let exclusions = ForecastExcludedTransaction::query().get().await?;
    assert_eq!(exclusions.len(), 1);
    assert_eq!(exclusions[0].transaction_id, world.spike.id);
    assert_eq!(exclusions[0].reason, ForecastExclusionReason::OneOff);

    Ok(())
}

#[laravel::test]
async fn it_returns_the_yearly_line_a_repeating_charge_would_become_creating_nothing(
    _app: Application,
) -> laravel::Result<()> {
    let mut world = world().await?;

    let candidate = spike_answers::answer(&mut world.spike, ForecastSpikeAnswer::Repeats)
        .await?
        .expect("a candidate");

    assert_eq!(candidate.kind, ForecastSuggestionKind::Annual);
    assert_eq!(candidate.frequency, ForecastFrequency::Yearly);
    assert_eq!(candidate.confidence, ForecastConfidence::Review);
    assert_eq!(candidate.account_id, world.account.id);
    assert_eq!(candidate.category_id, Some(world.category.id));
    assert_eq!(candidate.amount, -120_000);
    assert_eq!(candidate.next_date.to_string(), "2027-11-20");
    assert_eq!(candidate.transaction_ids, vec![world.spike.id]);
    assert!(candidate.fingerprint.is_some_and(|fingerprint| !fingerprint.is_empty()));
    assert_eq!(ForecastItem::query().count().await?, 0);
    assert_eq!(ForecastExcludedTransaction::query().count().await?, 0);

    Ok(())
}

#[laravel::test]
async fn it_puts_a_charge_back_into_the_estimate_when_the_answer_changes_to_repeats(
    _app: Application,
) -> laravel::Result<()> {
    let mut world = world().await?;
    spike_answers::answer(&mut world.spike, ForecastSpikeAnswer::OneOff).await?;

    spike_answers::answer(&mut world.spike, ForecastSpikeAnswer::Repeats).await?;

    assert_eq!(ForecastExcludedTransaction::query().count().await?, 0);

    Ok(())
}

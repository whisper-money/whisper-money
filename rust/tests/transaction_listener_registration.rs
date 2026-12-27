//! Which listeners the transaction events reach, ported from
//! `tests/Feature/Events/TransactionListenerRegistrationTest.php`. Each queued listener is
//! queued once per event; the forecast ones are a job queued by a listener that checks the
//! audience first.

use app::enums::AccountType;
use app::events::{TransactionCreated, TransactionDeleted, TransactionUpdated};
use app::jobs::MatchTransactionToForecast;
use app::listeners::{
    AssignTransactionToBudget, reassign_updated_transaction_to_budget, unassign_transaction_from_budget,
};
use app::models::{Account, ForecastItem, ForecastMatch, Transaction, User};
use laravel::event::Queued;
use laravel::model::create;
use laravel::queue;
use laravel::testing::prelude::*;

async fn a_transaction() -> laravel::Result<(User, Transaction)> {
    let user = create!(User::factory().onboarded() {}).await?;
    let account = create!(Account::factory() { user_id: user.id, r#type: AccountType::Checking }).await?;
    let transaction = create!(Transaction::factory() { user_id: user.id, account_id: account.id }).await?;

    Ok((user, transaction))
}

#[laravel::test]
async fn it_registers_each_transaction_listener_exactly_once_created_dispatches_budget_assignment_once(
    _app: Application,
) -> laravel::Result<()> {
    let (_user, transaction) = a_transaction().await?;
    let queue = queue::fake();

    TransactionCreated { transaction }.dispatch().await?;

    queue.assert_pushed_times::<Queued<AssignTransactionToBudget>>(1);

    Ok(())
}

#[laravel::test]
async fn it_registers_each_transaction_listener_exactly_once_updated_dispatches_budget_assignment_once(
    _app: Application,
) -> laravel::Result<()> {
    let (_user, transaction) = a_transaction().await?;
    let queue = queue::fake();

    TransactionUpdated {
        transaction,
        changed: vec!["amount".to_owned()],
    }
    .dispatch()
    .await?;

    queue.assert_pushed_times::<Queued<reassign_updated_transaction_to_budget>>(1);

    Ok(())
}

#[laravel::test]
async fn it_registers_each_transaction_listener_exactly_once_deleted_dispatches_budget_unassignment_once(
    _app: Application,
) -> laravel::Result<()> {
    let (_user, transaction) = a_transaction().await?;
    let queue = queue::fake();

    TransactionDeleted { transaction }.dispatch().await?;

    queue.assert_pushed_times::<Queued<unassign_transaction_from_budget>>(1);

    Ok(())
}

#[test]
fn the_budget_unassignment_is_retried_after_a_deadlock() {
    let options = Queued::<unassign_transaction_from_budget>::options();

    assert_eq!(options.tries, Some(3));
    assert_eq!(options.backoff, [1.seconds(), 5.seconds()]);
}

async fn forecast_audience_transaction() -> laravel::Result<Transaction> {
    let (user, transaction) = a_transaction().await?;
    user.features().activate(app::features::forecast).await?;
    create!(ForecastItem::factory() { user_id: user.id, account_id: transaction.account_id }).await?;

    Ok(transaction)
}

#[laravel::test]
async fn it_registers_each_forecast_matching_listener_exactly_once_created(_app: Application) -> laravel::Result<()> {
    let transaction = forecast_audience_transaction().await?;
    let queue = queue::fake();

    TransactionCreated { transaction }.dispatch().await?;

    queue.assert_pushed_times::<MatchTransactionToForecast>(1);

    Ok(())
}

#[laravel::test]
async fn it_registers_each_forecast_matching_listener_exactly_once_updated(_app: Application) -> laravel::Result<()> {
    let transaction = forecast_audience_transaction().await?;
    let queue = queue::fake();

    // An update event is only queued for an edit that changes what a match reads.
    TransactionUpdated {
        transaction,
        changed: vec!["amount".to_owned()],
    }
    .dispatch()
    .await?;

    queue.assert_pushed_times::<MatchTransactionToForecast>(1);

    Ok(())
}

#[laravel::test]
async fn it_registers_the_forecast_unmatching_listener_on_delete_in_line(_app: Application) -> laravel::Result<()> {
    let found = create!(ForecastMatch::factory() {}).await?;
    let transaction = Transaction::find(found.transaction_id).await?.expect("the transaction");

    TransactionDeleted { transaction }.dispatch().await?;

    let remaining = ForecastMatch::query()
        .filter(ForecastMatch::id.eq(found.id))
        .exists()
        .await?;
    assert!(!remaining);

    Ok(())
}

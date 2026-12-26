//! `App\Services\BudgetNotificationService`: the one email, at most, an assignment raises per
//! budget, about the period in progress on the owner's today.

use laravel::mail;
use laravel::model::ModelList;
use laravel::str::Uuid;

use crate::enums::BudgetNotificationType;
use crate::mail::BudgetNotificationEmail;
use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{Budget, BudgetPeriod, Transaction, User};

/// The share of the limit that counts as close to it (`CLOSE_TO_LIMIT_THRESHOLD`).
const CLOSE_TO_LIMIT_THRESHOLD: f64 = 0.9;

/// The flags a limit alert sets, the first of them the one claimed.
const OVER_LIMIT: [Flag; 2] = [Flag::OverLimit, Flag::CloseToLimit];
const CLOSE_TO_LIMIT: [Flag; 1] = [Flag::CloseToLimit];

#[derive(Clone, Copy)]
enum Flag {
    CloseToLimit,
    OverLimit,
}

/// Reacts to `transaction` now belonging to `matching` periods, newly to the `created` ones:
/// `handleAssignment()`. Only the period covering the owner's today of each running budget is
/// news.
///
/// # Errors
///
/// Fails when the periods can't be read or a mail can't be queued.
pub async fn handle_assignment(transaction: &Transaction, matching: &[Uuid], created: &[Uuid]) -> laravel::Result<()> {
    let Some(user) = User::find(transaction.user_id).await? else {
        return Ok(());
    };
    if matching.is_empty() || !user.can_receive_emails().await? {
        return Ok(());
    }

    let mut periods = BudgetPeriod::query()
        .filter(BudgetPeriod::id.is_in(matching.to_vec()) & BudgetPeriod::covering(user.local_today()))
        .get()
        .await?;
    periods.load(BudgetPeriod::budget).await?;

    for period in periods {
        let Some(budget) = period
            .budget
            .try_loaded()
            .filter(|budget| !budget.is_deleted() && !budget.is_archived())
            .cloned()
        else {
            continue;
        };
        let is_newly_assigned = created.contains(&period.id);
        process_period(&user, transaction, &budget, &period, is_newly_assigned).await?;
    }

    Ok(())
}

/// The most severe email that applies and wasn't sent for this crossing yet; else the new
/// transaction notice when the budget wants it (`processPeriod()`).
async fn process_period(
    user: &User,
    transaction: &Transaction,
    budget: &Budget,
    period: &BudgetPeriod,
    is_newly_assigned: bool,
) -> laravel::Result<()> {
    let allocated = period.allocated_amount;
    let spent = period.spent_amount().await?;
    if allocated > 0 {
        #[allow(clippy::cast_precision_loss, reason = "PHP divides as floats too")]
        let ratio = spent as f64 / allocated as f64;

        if ratio >= 1.0 {
            if budget.notify_on_over_limit && claim(period, &OVER_LIMIT).await? {
                return send(
                    user,
                    budget,
                    period,
                    BudgetNotificationType::OverLimit,
                    transaction,
                    spent,
                )
                .await;
            }
        } else if ratio >= CLOSE_TO_LIMIT_THRESHOLD {
            if budget.notify_on_close_to_limit && claim(period, &CLOSE_TO_LIMIT).await? {
                return send(
                    user,
                    budget,
                    period,
                    BudgetNotificationType::CloseToLimit,
                    transaction,
                    spent,
                )
                .await;
            }
        } else {
            // Back under both thresholds (a refund): the next crossing may notify again.
            BudgetPeriod::query()
                .filter(
                    BudgetPeriod::id.eq(period.id)
                        & (BudgetPeriod::close_to_limit_notified.eq(true) | BudgetPeriod::over_limit_notified.eq(true)),
                )
                .update()
                .close_to_limit_notified(false)
                .over_limit_notified(false)
                .await?;
        }
    }

    if is_newly_assigned && budget.notify_on_new_transaction {
        send(
            user,
            budget,
            period,
            BudgetNotificationType::NewTransaction,
            transaction,
            spent,
        )
        .await?;
    }

    Ok(())
}

/// Flips the flags from false to true when the first still is, so only one worker sends.
async fn claim(period: &BudgetPeriod, flags: &[Flag]) -> laravel::Result<bool> {
    let unclaimed = match flags[0] {
        Flag::CloseToLimit => BudgetPeriod::close_to_limit_notified.eq(false),
        Flag::OverLimit => BudgetPeriod::over_limit_notified.eq(false),
    };
    let mut update = BudgetPeriod::query()
        .filter(BudgetPeriod::id.eq(period.id) & unclaimed)
        .update();
    for flag in flags {
        update = match flag {
            Flag::CloseToLimit => update.close_to_limit_notified(true),
            Flag::OverLimit => update.over_limit_notified(true),
        };
    }

    Ok(update.await? == 1)
}

async fn send(
    user: &User,
    budget: &Budget,
    period: &BudgetPeriod,
    r#type: BudgetNotificationType,
    transaction: &Transaction,
    spent: i64,
) -> laravel::Result<()> {
    let mut transaction = transaction.clone();
    transaction.load_missing(Transaction::account).await?;

    mail::to((user.email.as_str(), user.name.as_str()))
        .queue(BudgetNotificationEmail {
            user: user.clone(),
            budget: budget.clone(),
            period: period.clone(),
            r#type,
            transaction: Some(transaction),
            spent,
        })
        .on_queue("emails")
        .await
}

//! Listeners of the events in [`crate::events`] that ports a PHP listener.

use laravel::event::{Event, listener};
use laravel::model::update;
use laravel::time::ToSpan;

use crate::actions::default_categories::create_default_categories;
use crate::config::mail::DripEmails;
use crate::enums::CategorySource;
use crate::events::{Login, Registered, TransactionCreated, TransactionDeleted, TransactionUpdated, Verified};
use crate::http::middleware::current_language;
use crate::jobs::MatchTransactionToForecast;
use crate::jobs::ai::{CategorizeTransactionWithAi, should_categorize};
use crate::jobs::drip::{
    SendFeedbackEmailJob, SendImportHelpEmailJob, SendOnboardingReminderEmailJob, SendWelcomeEmailJob,
};
use crate::models::concerns::SoftDeletes;
use crate::models::{Transaction, User};
use crate::notifications::VerifyEmailNotification;
use crate::services::automation_rules::AutomationRuleService;
use crate::services::budget_transactions::BudgetTransactions;
use crate::services::forecast::{audience, matcher};
use crate::services::resend::ResendService;

/// Records when the user last signed in, without firing model events:
/// `App\Listeners\UpdateLastLoggedInAt`.
// @parity listener:App\Listeners\UpdateLastLoggedInAt@handle
#[listener]
pub async fn update_last_logged_in_at(event: Event<Login>) -> laravel::Result<()> {
    let mut user = event.user.clone();

    update!(user {
        last_logged_in_at: Some(laravel::now().timestamp())
    })
    .quietly()
    .await?;

    Ok(())
}

/// Emails a new user the link that verifies their address, unless they start out verified, as
/// they do while email verification is off: Laravel's `SendEmailVerificationNotification`, which
/// the framework registers for `Registered`.
#[listener]
pub async fn send_email_verification_notification(event: Event<Registered>) -> laravel::Result<()> {
    if event.user.email_verified_at.is_some() {
        return Ok(());
    }

    VerifyEmailNotification::send_to(&event.user).await
}

/// Gives a new user the default categories of their language: the `FortifyServiceProvider`
/// closure that runs `CreateDefaultCategories`.
// @parity listener:closure:Illuminate\Auth\Events\Registered@app/Providers/FortifyServiceProvider.php
#[listener]
pub async fn seed_default_categories(event: Event<Registered>) -> laravel::Result<()> {
    let mut user = event.user.clone();

    create_default_categories(&mut user, &current_language()).await
}

/// Queues the onboarding emails for a new user, each on its delay: `App\Listeners\ScheduleDripEmailsListener`.
/// Every job checks again, when it runs, whether its email still applies.
// @parity listener:App\Listeners\ScheduleDripEmailsListener@handle
#[listener]
pub async fn schedule_drip_emails(event: Event<Registered>) -> laravel::Result<()> {
    if !DripEmails::enabled().await? {
        return Ok(());
    }

    let user = &event.user;
    SendWelcomeEmailJob { user: user.clone() }
        .dispatch()
        .delay(30.minutes())
        .await?;
    SendOnboardingReminderEmailJob { user: user.clone() }
        .dispatch()
        .delay(1.days())
        .await?;
    SendImportHelpEmailJob { user: user.clone() }
        .dispatch()
        .delay(1.days())
        .await?;
    SendFeedbackEmailJob { user: user.clone() }
        .dispatch()
        .delay(5.days())
        .await?;

    Ok(())
}

/// Adds a user who verified their email address to the Resend contacts, on the queue:
/// `App\Listeners\SyncUserToResendListener`. The user is read afresh, as PHP's
/// `SerializesModels` restores them: one who has since left is not added (PHP's job fails
/// on the missing model instead).
// @parity listener:App\Listeners\SyncUserToResendListener@handle
#[listener(queued)]
pub async fn sync_user_to_resend(event: Event<Verified>) -> laravel::Result<()> {
    let Some(resend) = ResendService::configured().await? else {
        tracing::warn!("Resend API key not configured, skipping contact sync");
        return Ok(());
    };

    let Some(user) = User::query()
        .filter(User::id.eq(event.user.id) & User::not_deleted())
        .first()
        .await?
    else {
        return Ok(());
    };

    Ok(resend.create_contact(&user).await?)
}

/// Assigns a created or edited transaction to the budgets that track it, on the queue, with the
/// budget emails that raises: `App\Listeners\AssignTransactionToBudget`. An import's creation is
/// skipped: the import assigns its rows in one batch per chunk.
// @parity listener:App\Listeners\AssignTransactionToBudget@handle
pub struct AssignTransactionToBudget;

#[listener(queued)]
impl AssignTransactionToBudget {
    fn should_queue(event: &TransactionCreated) -> bool {
        event.transaction.import_id.is_none()
    }

    async fn handle(event: Event<TransactionCreated>) -> laravel::Result<()> {
        assign_to_budgets(event.transaction.clone()).await
    }
}

/// [`AssignTransactionToBudget`] for an edit, which is assigned whatever created the row.
#[listener(queued)]
pub async fn reassign_updated_transaction_to_budget(event: Event<TransactionUpdated>) -> laravel::Result<()> {
    assign_to_budgets(event.transaction.clone()).await
}

/// The row is read afresh, as PHP's `SerializesModels` restores it (trashed rows included): an
/// older event handled last must not write the snapshots of a category or date since changed.
async fn assign_to_budgets(transaction: Transaction) -> laravel::Result<()> {
    let Some(transaction) = Transaction::query()
        .filter(Transaction::id.eq(transaction.id))
        .with(Transaction::labels)
        .first()
        .await?
    else {
        return Ok(());
    };

    BudgetTransactions::default()
        .assign_transaction(transaction, true)
        .await
}

/// Takes a deleted transaction out of its budgets, on the queue:
/// `App\Listeners\UnassignTransactionFromBudget`.
// @parity listener:App\Listeners\UnassignTransactionFromBudget@handle
#[listener(queued)]
pub async fn unassign_transaction_from_budget(event: Event<TransactionDeleted>) -> laravel::Result<()> {
    let mut transaction = event.transaction.clone();
    transaction.load_missing(Transaction::user).await?;
    if transaction.user.is_deleted() {
        return Ok(());
    }

    BudgetTransactions::unassign_transaction(&transaction).await?;

    Ok(())
}

/// What a forecast match reads: the amount, date and account, and the fields a recognition rule
/// can test (`MatchTransactionToForecast::MATCHED_ON`).
const MATCHED_ON: [&str; 8] = [
    "amount",
    "transaction_date",
    "account_id",
    "description",
    "category_id",
    "notes",
    "creditor_name",
    "debtor_name",
];

/// Matches a created transaction to the forecast line it pays, on the queue:
/// `App\Listeners\MatchTransactionToForecast`. Nothing is queued for a row a full import writes
/// (the import matches its rows in bulk), nor for a user without the `Forecast` flag or a forecast
/// line. PHP's `shouldQueue()` asks the database, which a queued listener's hook can't here: this
/// listener asks it, then queues [`MatchTransactionToForecast`].
// @parity listener:App\Listeners\MatchTransactionToForecast@handle
#[listener]
pub async fn match_transaction_to_forecast(event: Event<TransactionCreated>) -> laravel::Result<()> {
    if event.transaction.import_id.is_some() {
        return Ok(());
    }

    queue_forecast_match(&event.transaction).await
}

/// [`match_transaction_to_forecast`] for an edit, queued only when the edit changed what a match
/// reads.
#[listener]
pub async fn rematch_updated_transaction_to_forecast(event: Event<TransactionUpdated>) -> laravel::Result<()> {
    if !event.was_changed(&MATCHED_ON) {
        return Ok(());
    }

    queue_forecast_match(&event.transaction).await
}

async fn queue_forecast_match(transaction: &Transaction) -> laravel::Result<()> {
    if audience::matches_transaction(transaction).await? {
        MatchTransactionToForecast {
            transaction_id: transaction.id,
        }
        .dispatch()
        .await?;
    }

    Ok(())
}

/// Drops a deleted transaction's forecast match, in line and whatever the flag, so a match never
/// outlives its transaction: `App\Listeners\UnmatchTransactionFromForecast`.
// @parity listener:App\Listeners\UnmatchTransactionFromForecast@handle
#[listener]
pub async fn unmatch_transaction_from_forecast(event: Event<TransactionDeleted>) -> laravel::Result<()> {
    matcher::unmatch(event.transaction.id).await
}

/// Runs the user's automation rules on a new transaction, unless a person categorized it on the
/// way in (`manual`): the split dialog, a hand-made row. `App\Listeners\ApplyAutomationRules`.
// @parity listener:App\Listeners\ApplyAutomationRules@handle
#[listener]
pub async fn apply_automation_rules(event: Event<TransactionCreated>) -> laravel::Result<()> {
    if event.transaction.category_source == Some(CategorySource::Manual) {
        return Ok(());
    }

    let mut transaction = event.transaction.clone();
    AutomationRuleService::default()
        .apply_rules(&mut transaction, true)
        .await?;

    Ok(())
}

/// Sends a new uncategorized transaction to the AI categorizer, on the `ai` queue:
/// `App\Listeners\CategorizeTransactionWithAi`. Nothing is queued for a categorized row (the rules
/// may have just categorized it), an import's, or a user not onboarded or not let through the gate.
/// PHP's `shouldQueue()` asks the database, which a queued listener's hook can't here: this listener
/// asks it, then queues [`CategorizeTransactionWithAi`].
// @parity listener:App\Listeners\CategorizeTransactionWithAi@handle
#[listener]
pub async fn categorize_transaction_with_ai(event: Event<TransactionCreated>) -> laravel::Result<()> {
    if event.transaction.category_id.is_some() || event.transaction.import_id.is_some() {
        return Ok(());
    }
    let Some(transaction) = Transaction::find(event.transaction.id).await? else {
        return Ok(());
    };
    if should_categorize(&transaction).await?.is_some() {
        CategorizeTransactionWithAi::dispatch_for(transaction.id).await?;
    }

    Ok(())
}

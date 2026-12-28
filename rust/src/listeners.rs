//! Listeners of the events in [`crate::events`] that ports a PHP listener.

use std::time::Duration;

use laravel::auth::events::LoggedIn;
use laravel::db::values;
use laravel::event::{Event, listener};
use laravel::model::update;
use laravel::queue::JobTimedOut;
use laravel::queue::events::{JobOutcome, JobProcessed};
use laravel::time::{Timestamp, ToSpan};
use serde::Deserialize;
use serde_json::Value;

use crate::actions::default_categories::create_default_categories;
use crate::actions::{cashier_webhooks, subscriptions};
use crate::config::mail::DripEmails;
use crate::config::services::Services;
use crate::enums::{CategorySource, UpsellSource};
use crate::events::{
    Registered, TransactionCreated, TransactionDeleted, TransactionUpdated, Verified, WebhookHandled, WebhookReceived,
};
use crate::http::handlers::is_empty_value;
use crate::http::middleware::current_language;
use crate::jobs::MatchTransactionToForecast;
use crate::jobs::ai::{CategorizeTransactionWithAi, should_categorize};
use crate::jobs::drip::{
    SendFeedbackEmailJob, SendImportHelpEmailJob, SendOnboardingReminderEmailJob, SendWelcomeEmailJob,
};
use crate::models::concerns::SoftDeletes;
use crate::models::subscription::stripe_status;
use crate::models::{FailedInvoice, FreePlanSurveyResponse, Subscription, Transaction, User};
use crate::notifications::VerifyEmailNotification;
use crate::pricing::PLANS;
use crate::services::automation_rules::AutomationRuleService;
use crate::services::budget_transactions::BudgetTransactions;
use crate::services::error_tracking;
use crate::services::forecast::{audience, matcher};
use crate::services::resend::ResendService;
use crate::services::stripe::Stripe;
use crate::services::stripe_invoice::InvoicePayload;
use crate::services::stripe_subscription::{filled, timestamp};
use crate::services::{billing_notices, discord, dunning, stripe_announcement};
use crate::support::cache_store::SerializedValues;

/// Reports each failed attempt of a job, as PHP's worker does. The framework reports only the one a
/// job fails for good with, and logs a warning for the ones it retries. A timeout kills PHP's worker
/// before it can report it.
#[listener]
pub async fn report_retried_job(event: Event<JobProcessed>) -> laravel::Result<()> {
    if event.outcome == JobOutcome::Retrying
        && let Some(error) = &event.error
        && !error.is::<JobTimedOut>()
        && !error_tracking::is_expected(error)
    {
        laravel::report(error.clone());
    }

    Ok(())
}

/// Records when the user last signed in, without firing model events:
/// `App\Listeners\UpdateLastLoggedInAt`. The guard dispatches `LoggedIn` where PHP's dispatches
/// `Login`: when a user signs in, and when a remember cookie signs them back in.
// @parity listener:App\Listeners\UpdateLastLoggedInAt@handle
#[listener]
pub async fn update_last_logged_in_at(event: Event<LoggedIn<User>>) -> laravel::Result<()> {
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
#[listener(queued, tries = 3)]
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

#[listener(queued, tries = 3)]
impl AssignTransactionToBudget {
    fn should_queue(event: &TransactionCreated) -> bool {
        event.transaction.import_id.is_none()
    }

    async fn handle(event: Event<TransactionCreated>) -> laravel::Result<()> {
        assign_to_budgets(event.transaction.clone()).await
    }
}

/// [`AssignTransactionToBudget`] for an edit, which is assigned whatever created the row.
#[listener(queued, tries = 3)]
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
/// `App\Listeners\UnassignTransactionFromBudget`. The delete can lose a deadlock to a concurrent
/// assignment; giving up would leave the deleted transaction in the budget's spent amount.
// @parity listener:App\Listeners\UnassignTransactionFromBudget@handle
#[listener(queued, tries = 3, backoff = [1.seconds(), 5.seconds()])]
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

/// How long a webhook announced on Discord is remembered.
const ANNOUNCED_FOR: Duration = Duration::from_hours(24);

/// Tells the team's Discord channel about the subscriptions and payments Stripe reports, on the
/// queue: `App\Listeners\PostStripeEventToDiscord`. Stripe sends a webhook again until it is
/// answered and the queue may retry the job, so the first to claim the event's id announces it.
// @parity listener:App\Listeners\PostStripeEventToDiscord@handle
#[listener(queued, tries = 3)]
pub async fn post_stripe_event_to_discord(event: Event<WebhookReceived>) -> laravel::Result<()> {
    let payload = &event.payload;
    let Some(name) = payload["type"].as_str() else {
        return Ok(());
    };
    if let Some(id) = filled(&payload["id"])
        && !SerializedValues::database()?
            .claim(&format!("discord:stripe-event:{id}"), ANNOUNCED_FOR)
            .await?
    {
        return Ok(());
    }
    let Some(embed) = stripe_announcement::embed(name, payload).await else {
        return Ok(());
    };

    let webhook_url = Services::current().await?.discord_webhook_url;
    discord::send(webhook_url.as_deref(), "", vec![embed]).await
}

/// Keeps the invoices Stripe can't collect in step with it, and queues the first email about each:
/// `App\Listeners\SyncFailedInvoicesFromStripe`.
// @parity listener:App\Listeners\SyncFailedInvoicesFromStripe@handle
#[listener]
pub async fn sync_failed_invoices_from_stripe(event: Event<WebhookReceived>) -> laravel::Result<()> {
    let object = &event.payload["data"]["object"];
    let id = object["id"].as_str().unwrap_or_default();

    match event.payload["type"].as_str().unwrap_or_default() {
        "invoice.payment_failed" => dunning::record_failure(InvoicePayload(object)).await,
        "invoice.payment_action_required" => dunning::record_action_required(InvoicePayload(object)).await,
        "invoice.paid" | "invoice.payment_succeeded" | "invoice.voided" | "invoice.marked_uncollectible" => {
            dunning::resolve_invoice(id).await
        }
        "customer.subscription.deleted" => dunning::resolve_subscription(id).await,
        _ => Ok(()),
    }
}

/// Keeps the local pause window in step with Stripe's `pause_collection`, so a pause set or lifted
/// elsewhere (Stripe's dashboard, the automatic resume) counts here too:
/// `App\Listeners\SyncSubscriptionPauseFromStripe`.
///
/// Stripe doesn't deliver events in order, and an older one landing after a pause was set would
/// lift it here while Stripe keeps voiding invoices, so the pause is read from the subscription as
/// Stripe has it now. When Stripe can't be asked the pause is left as it is: the next event syncs
/// it.
///
/// A subscription whose owner deleted their account is left alone; PHP fails on the missing owner.
// @parity listener:App\Listeners\SyncSubscriptionPauseFromStripe@handle
#[listener]
pub async fn sync_subscription_pause_from_stripe(event: Event<WebhookHandled>) -> laravel::Result<()> {
    if !matches!(
        event.payload["type"].as_str(),
        Some("customer.subscription.created" | "customer.subscription.updated")
    ) {
        return Ok(());
    }

    let object = &event.payload["data"]["object"];
    let Some(mut subscription) = subscription_named_by(object).await? else {
        return Ok(());
    };
    // Most events are about something else, and not worth a call to Stripe.
    if is_empty_value(&object["pause_collection"]) && subscription.pause_starts_at.is_none() {
        return Ok(());
    }
    if !is_known_to_stripe(&subscription).await? {
        return Ok(());
    }

    let stripe = Stripe::new().retrying(cashier_webhooks::NETWORK_RETRIES);
    let current = match stripe.subscription(&subscription.stripe_id, &[]).await {
        Ok(current) => current,
        Err(error) => {
            laravel::report(error);
            return Ok(());
        }
    };
    let (pause_starts_at, pause_resumes_at) = pause_window(&subscription, &current);

    update!(subscription {
        pause_starts_at: pause_starts_at,
        pause_resumes_at: pause_resumes_at,
    })
    .await
}

/// The window to store for the pause Stripe has. Stripe doesn't record when a pause starts: one set
/// from the app keeps the start and end the app gave it, one moved elsewhere its start, and one
/// first seen here starts once the period already paid for ends, or now when it is over before that.
fn pause_window(subscription: &Subscription, current: &Value) -> (Option<Timestamp>, Option<Timestamp>) {
    let pause = &current["pause_collection"];
    if is_empty_value(pause) {
        return (None, None);
    }

    let resumes_at = timestamp(&pause["resumes_at"]);
    let stored = subscription.pause_resumes_at;
    if resumes_at.is_some() && stored.map(Subscription::stripe_resumes_at) == resumes_at {
        return (subscription.pause_starts_at, stored);
    }
    if subscription.has_pause() {
        return (subscription.pause_starts_at, resumes_at);
    }

    let now = laravel::now().timestamp();
    let starts_at = timestamp(&current["items"]["data"][0]["current_period_end"])
        .filter(|period_end| resumes_at.is_none_or(|resumes_at| *period_end < resumes_at))
        .unwrap_or(now);

    (Some(starts_at), resumes_at)
}

/// Forgets a switch to monthly once the schedule carrying it is gone: released after its first monthly
/// month as planned, taken off in Stripe's dashboard, or the subscription ended:
/// `App\Listeners\SyncMonthlySwitchFromStripe`.
///
/// An event from before the schedule was attached carries none either, and may land late, so it is read
/// from the subscription as Stripe has it now. When Stripe can't be asked the next event syncs it.
// @parity listener:App\Listeners\SyncMonthlySwitchFromStripe@handle
#[listener]
pub async fn sync_monthly_switch_from_stripe(event: Event<WebhookHandled>) -> laravel::Result<()> {
    let has_ended = match event.payload["type"].as_str() {
        Some("customer.subscription.updated") => false,
        Some("customer.subscription.deleted") => true,
        _ => return Ok(()),
    };
    let object = &event.payload["data"]["object"];
    let Some(mut subscription) = subscription_named_by(object).await? else {
        return Ok(());
    };
    if !subscription.has_monthly_switch() || !is_empty_value(&object["schedule"]) {
        return Ok(());
    }

    if !has_ended {
        if !is_known_to_stripe(&subscription).await? {
            return Ok(());
        }
        let stripe = Stripe::new().retrying(cashier_webhooks::NETWORK_RETRIES);
        match stripe.subscription(&subscription.stripe_id, &[]).await {
            Ok(current) if is_empty_value(&current["schedule"]) => {}
            Ok(_) => return Ok(()),
            Err(error) => {
                laravel::report(error);
                return Ok(());
            }
        }
    }

    update!(subscription {
        switches_to_monthly_at: None
    })
    .await
}

/// Puts back the status of a subscription with a failed invoice open as Stripe has it now, after the
/// webhook wrote the one in its event (see [`subscriptions::sync_billing_status`]): the payment banner and
/// the dunning emails read that copy. `App\Listeners\SyncSubscriptionStatusFromStripe`.
// @parity listener:App\Listeners\SyncSubscriptionStatusFromStripe@handle
#[listener]
pub async fn sync_subscription_status_from_stripe(event: Event<WebhookHandled>) -> laravel::Result<()> {
    if event.payload["type"] != "customer.subscription.updated" {
        return Ok(());
    }
    let Some(mut subscription) = subscription_named_by(&event.payload["data"]["object"]).await? else {
        return Ok(());
    };
    let is_chased = FailedInvoice::query()
        .filter(FailedInvoice::open() & FailedInvoice::stripe_subscription_id.eq(&subscription.stripe_id))
        .exists()
        .await?;
    if !is_chased {
        return Ok(());
    }
    if !is_known_to_stripe(&subscription).await? {
        return Ok(());
    }

    let stripe = Stripe::new().retrying(cashier_webhooks::NETWORK_RETRIES);
    match subscriptions::sync_billing_status(&stripe, &mut subscription).await {
        // Left as the webhook wrote it: the next event, or the email's own check, gets another chance.
        Err(error) => subscriptions::report_stripe_error(error),
        synced => synced,
    }
}

/// Copies the attribution the checkout put in the subscription's metadata onto its row, each column
/// only while it is empty, so a later event never overwrites the first attribution:
/// `App\Listeners\PersistCheckoutAttributionFromStripe`.
// @parity listener:App\Listeners\PersistCheckoutAttributionFromStripe@handle
#[listener]
pub async fn persist_checkout_attribution_from_stripe(event: Event<WebhookHandled>) -> laravel::Result<()> {
    let is_subscription_event = event.payload["type"]
        .as_str()
        .is_some_and(|name| name.starts_with("customer.subscription."));
    let object = &event.payload["data"]["object"];
    let Some(stripe_id) = object["id"].as_str().filter(|_| is_subscription_event) else {
        return Ok(());
    };

    let metadata = &object["metadata"];
    let row = || Subscription::query().filter(Subscription::stripe_id.eq(stripe_id));
    if let Ok(source) = UpsellSource::deserialize(&metadata["upsell_source"]) {
        row()
            .filter(Subscription::upsell_source.is_null())
            .update_values(values! { upsell_source: source })
            .await?;
    }
    if let Some(plan) = metadata["preselected_plan"]
        .as_str()
        .filter(|plan| PLANS.contains(plan))
    {
        row()
            .filter(Subscription::preselected_plan.is_null())
            .update_values(values! { preselected_plan: plan })
            .await?;
    }

    Ok(())
}

/// Warns a user whose trial is about to end, once per event: `App\Listeners\SendTrialEndingEmail`.
// @parity listener:App\Listeners\SendTrialEndingEmail@handle
#[listener]
pub async fn send_trial_ending_email(event: Event<WebhookReceived>) -> laravel::Result<()> {
    if event.payload["type"] != "customer.subscription.trial_will_end" {
        return Ok(());
    }

    billing_notices::trial_will_end(&event.payload).await
}

/// Warns a yearly subscriber that their plan is about to renew:
/// `App\Listeners\SendAnnualRenewalReminder`.
// @parity listener:App\Listeners\SendAnnualRenewalReminder@handle
#[listener]
pub async fn send_annual_renewal_reminder(event: Event<WebhookReceived>) -> laravel::Result<()> {
    if event.payload["type"] != "invoice.upcoming" {
        return Ok(());
    }

    billing_notices::renewal_upcoming(&event.payload).await
}

/// Asks someone whose subscription is over what was missing, once Cashier's part has ended it here:
/// `App\Listeners\SendSubscriptionCancelledEmail`.
// @parity listener:App\Listeners\SendSubscriptionCancelledEmail@handle
#[listener]
pub async fn send_subscription_cancelled_email(event: Event<WebhookHandled>) -> laravel::Result<()> {
    if event.payload["type"] != "customer.subscription.deleted" {
        return Ok(());
    }

    billing_notices::subscription_deleted(&event.payload).await
}

/// The statuses that turn a user who answered the free-plan survey into a converted one.
const CONVERTED_STATUSES: [&str; 2] = [stripe_status::TRIALING, stripe_status::ACTIVE];

/// Stamps `converted_at` on a user's free-plan survey answers the moment their subscription becomes
/// `trialing` or `active`: `App\Listeners\MarkFreePlanSurveyResponsesConverted`. An update that
/// leaves the status alone, such as a renewal, is no conversion, and answers already stamped keep
/// their date.
// @parity listener:App\Listeners\MarkFreePlanSurveyResponsesConverted@handle
#[listener]
pub async fn mark_free_plan_survey_responses_converted(event: Event<WebhookHandled>) -> laravel::Result<()> {
    if !starts_subscription(&event.payload) {
        return Ok(());
    }
    let Some(subscription) = subscription_named_by(&event.payload["data"]["object"]).await? else {
        return Ok(());
    };

    FreePlanSurveyResponse::query()
        .filter(
            FreePlanSurveyResponse::user_id.eq(subscription.user_id) & FreePlanSurveyResponse::converted_at.is_null(),
        )
        .update_values(values! { converted_at: laravel::now().timestamp() })
        .await?;

    Ok(())
}

fn starts_subscription(payload: &Value) -> bool {
    let is_converted = |status: &Value| {
        status
            .as_str()
            .is_some_and(|status| CONVERTED_STATUSES.contains(&status))
    };
    if !is_converted(&payload["data"]["object"]["status"]) {
        return false;
    }

    match payload["type"].as_str() {
        Some("customer.subscription.created") => true,
        // Stripe lists the old status only when the update changed it.
        Some("customer.subscription.updated") => {
            let previous = &payload["data"]["previous_attributes"]["status"];
            !previous.is_null() && !is_converted(previous)
        }
        _ => false,
    }
}

/// The local copy of the subscription a webhook is about.
async fn subscription_named_by(object: &Value) -> laravel::Result<Option<Subscription>> {
    let Some(stripe_id) = filled(&object["id"]) else {
        return Ok(None);
    };

    Subscription::query()
        .filter(Subscription::stripe_id.eq(stripe_id))
        .first()
        .await
}

/// Whether Stripe can be asked about the subscription: its owner is still here, and isn't a seeded one.
async fn is_known_to_stripe(subscription: &Subscription) -> laravel::Result<bool> {
    match subscription.user().first().await? {
        Some(owner) => Ok(!owner.cannot_use_stripe().await?),
        None => Ok(false),
    }
}

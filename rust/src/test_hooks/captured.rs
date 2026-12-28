//! What the fakes recorded, as `/_test/captured/{kind}` lists it to the PHP driver: each record
//! names the PHP class its type ports ([`PortOf`]) and carries the type's fields as `payload`.
//!
//! The fakes only answer by type, so every ported mailable, notification, job and event is listed
//! below: add a line when porting one.

use std::fmt::Debug;

use laravel::auth::events::LoggedIn;
use laravel::event::{EventFake, Queued, QueuedListener};
use laravel::mail::{Email, MailFake, Mailable};
use laravel::model::{Created, Deleted, Updated};
use laravel::notification::NotificationFake;
use laravel::queue::{Job, QueueFake};
use serde::Serialize;
use serde_json::{Value, json};

use super::probe::{ProbeEvent, ProbeJob, ProbeMail, ProbeNotification};
use super::state::{Fakes, Kind};
use crate::events::{
    PasswordReset, RecoveryCodeReplaced, RecoveryCodesGenerated, Registered, TransactionCreated, TransactionDeleted,
    TransactionUpdated, TwoFactorAuthenticationChallenged, TwoFactorAuthenticationConfirmed,
    TwoFactorAuthenticationDisabled, TwoFactorAuthenticationEnabled, TwoFactorAuthenticationFailed,
    ValidTwoFactorAuthenticationCodeProvided, Verified, WebhookHandled, WebhookReceived,
};
use crate::jobs::ai::{
    CategorizeImportedTransactionsJob, CategorizeOnboardingTransactionsJob, CategorizeTransactionWithAi,
    CategorizeUncategorizedTransactionsJob, ClassifyRecurringChargesJob, GenerateRuleSuggestionsJob,
    RetryTransientAiCategorizationJob,
};
use crate::jobs::banking::{
    RecalculateHistoricalBalancesJob, SendDailyBankTransactionsSyncedEmailJob, SyncAllBankingConnectionsJob,
    SyncBankingConnectionJob, SyncBinanceHistoricalBalancesJob,
};
use crate::jobs::drip::{
    SendAchievementsEmailJob, SendAiConsentFollowUpEmailJob, SendAnnualRenewalEmailJob, SendBankReconnectEmailJob,
    SendConnectionExpiringEmailJob, SendFeedbackEmailJob, SendImportHelpEmailJob, SendInactiveBankedEmailJob,
    SendInactiveNoBankEmailJob, SendMonthlySummaryEmailJob, SendMonthlySummaryReminderEmailJob,
    SendOnboardingReminderEmailJob, SendPaymentActionRequiredEmailJob, SendPaymentFailedEmailJob,
    SendPaywallFollowUpEmailJob, SendPromoCodeEmailJob, SendSubscriptionCancelledEmailJob,
    SendSubscriptionResumingEmailJob, SendTrialEndingCanceledEmailJob, SendTrialEndingEmailJob, SendWelcomeEmailJob,
    WarmMonthlySummaryCardsJob,
};
use crate::jobs::newsletters::{DispatchNewsletterJob, SendNewsletterJob};
use crate::jobs::updates::SendUpdateEmailJob;
use crate::jobs::{
    ApplySingleAutomationRuleJob, AssignHistoricalTransactionsToBudget, GenerateHistoricalLoanBalancesJob,
    GenerateHistoricalRealEstateBalancesJob, MatchTransactionToForecast, MatchTransactionsToForecast,
    ProcessFullImportJob, ReEvaluateTransactionRulesJob, ReassignTransactionsToBudgets, RebuildCatchAllBudgetPeriods,
    UndoImportJob,
};
use crate::listeners::{
    AssignTransactionToBudget, reassign_updated_transaction_to_budget, unassign_transaction_from_budget,
};
use crate::mail::bank_health::BankHealthAlertEmail;
use crate::mail::bank_notices::{BankConnectFailedEmail, BankNoticeEmail, BankOutageEmail};
use crate::mail::banking::{
    BankTransactionsSyncedEmail, BankingConnectionActionRequiredEmail, BrokenBankLogosReportEmail,
    EnableBankingConnectionsCancelledEmail,
};
use crate::mail::drip::{
    AchievementsEmail, AiConsentFollowUpEmail, AnnualRenewalEmail, BankReconnectEmail, CancelledAfterPayingEmail,
    CancelledBeforePayingEmail, ConnectionExpiringEmail, FeedbackEmail, ImportHelpEmail, InactiveBankedEmail,
    InactiveNoBankEmail, MonthlySummaryEmail, MonthlySummaryReminderEmail, OnboardingReminderEmail,
    PaymentActionRequiredEmail, PaymentFailedEmail, PaywallFollowUpEmail, PromoCodeEmail, SubscriptionCancelledEmail,
    SubscriptionResumingEmail, TrialEndingCanceledEmail, TrialEndingEmail, WelcomeEmail,
};
use crate::mail::updates::UpdateEmail;
use crate::mail::{
    BudgetNotificationEmail, MonthlySavingsGoalReminderEmail, NewsletterMail, OnboardingImportLinkEmail,
    UserEmailsReportEmail,
};
use crate::models::User;
use crate::notifications::{
    AchievementUnlocked, AchievementsWelcome, Database, MonthlySavingsGoalClosed, MonthlySummaryReady, ResetPassword,
    VerifyEmailNotification,
};
use crate::parity::PortOf;

/// What the fake of this kind recorded, or `None` when the test didn't turn it on: the records of
/// the types listed below, and how many others it recorded, which the driver can't name.
pub fn captured(fakes: &Fakes, kind: Kind) -> Option<Value> {
    let (records, recorded) = match kind {
        Kind::Mail => fakes.mail.as_ref().map(|fake| (mail(fake), recorded(fake)))?,
        Kind::Notifications => fakes
            .notifications
            .as_ref()
            .map(|fake| (notifications(fake), recorded(fake)))?,
        Kind::Jobs => fakes.jobs.as_ref().map(|fake| (jobs(fake), recorded(fake)))?,
        Kind::Events => fakes.events.as_ref().map(|fake| (events(fake), recorded(fake)))?,
    };
    let unrecognized = recorded.saturating_sub(records.len());

    Some(json!({ "records": records, "unrecognized": unrecognized }))
}

/// How many things a fake recorded, whatever their type. The fakes only list records by type, except
/// in their `Debug` output, which lists every record on a line of its own...
///
/// The framework's own authentication events (`laravel::auth::events::*`, such as the
/// `UserAuthenticated` every signed-in request dispatches) aren't counted, except `LoggedIn`, which
/// stands for PHP's `Login`: the app dispatches the others PHP tests assert on (`Registered`,
/// `Verified`, `PasswordReset`) as its own ported events, listed below.
fn recorded(fake: &impl Debug) -> usize {
    format!("{fake:#?}")
        .lines()
        .filter(|line| line.starts_with("        \""))
        .filter(|line| !line.contains("\"laravel::auth::events::") || line.contains("::LoggedIn<"))
        .count()
}

fn mail(fake: &MailFake) -> Vec<Value> {
    [
        mail_of::<ProbeMail>(fake),
        mail_of::<OnboardingImportLinkEmail>(fake),
        mail_of::<BankingConnectionActionRequiredEmail>(fake),
        mail_of::<BankTransactionsSyncedEmail>(fake),
        mail_of::<EnableBankingConnectionsCancelledEmail>(fake),
        mail_of::<BrokenBankLogosReportEmail>(fake),
        mail_of::<BankHealthAlertEmail>(fake),
        mail_of::<BankOutageEmail>(fake),
        mail_of::<BankConnectFailedEmail>(fake),
        mail_of::<BankNoticeEmail>(fake),
        mail_of::<BudgetNotificationEmail>(fake),
        mail_of::<MonthlySummaryEmail>(fake),
        mail_of::<MonthlySummaryReminderEmail>(fake),
        mail_of::<AchievementsEmail>(fake),
        mail_of::<UserEmailsReportEmail>(fake),
        mail_of::<AiConsentFollowUpEmail>(fake),
        mail_of::<WelcomeEmail>(fake),
        mail_of::<OnboardingReminderEmail>(fake),
        mail_of::<ImportHelpEmail>(fake),
        mail_of::<FeedbackEmail>(fake),
        mail_of::<PromoCodeEmail>(fake),
        mail_of::<PaywallFollowUpEmail>(fake),
        mail_of::<InactiveNoBankEmail>(fake),
        mail_of::<InactiveBankedEmail>(fake),
        mail_of::<UpdateEmail>(fake),
        mail_of::<BankReconnectEmail>(fake),
        mail_of::<ConnectionExpiringEmail>(fake),
        mail_of::<PaymentFailedEmail>(fake),
        mail_of::<PaymentActionRequiredEmail>(fake),
        mail_of::<TrialEndingEmail>(fake),
        mail_of::<TrialEndingCanceledEmail>(fake),
        mail_of::<AnnualRenewalEmail>(fake),
        mail_of::<SubscriptionResumingEmail>(fake),
        mail_of::<SubscriptionCancelledEmail>(fake),
        mail_of::<CancelledBeforePayingEmail>(fake),
        mail_of::<CancelledAfterPayingEmail>(fake),
        mail_of::<MonthlySavingsGoalReminderEmail>(fake),
        mail_of::<NewsletterMail>(fake),
    ]
    .concat()
}

fn notifications(fake: &NotificationFake) -> Vec<Value> {
    [
        notifications_of::<ProbeNotification>(fake),
        notifications_of::<ResetPassword>(fake),
        notifications_of::<VerifyEmailNotification>(fake),
        notifications_of::<AchievementUnlocked>(fake),
        notifications_of::<AchievementsWelcome>(fake),
        notifications_of::<MonthlySummaryReady>(fake),
        notifications_of::<MonthlySavingsGoalClosed>(fake),
    ]
    .concat()
}

fn jobs(fake: &QueueFake) -> Vec<Value> {
    [
        jobs_of::<ProbeJob>(fake),
        jobs_of::<GenerateHistoricalLoanBalancesJob>(fake),
        jobs_of::<GenerateHistoricalRealEstateBalancesJob>(fake),
        jobs_of::<ReassignTransactionsToBudgets>(fake),
        jobs_of::<ProcessFullImportJob>(fake),
        jobs_of::<UndoImportJob>(fake),
        jobs_of::<ApplySingleAutomationRuleJob>(fake),
        jobs_of::<ReEvaluateTransactionRulesJob>(fake),
        jobs_of::<AssignHistoricalTransactionsToBudget>(fake),
        jobs_of::<RebuildCatchAllBudgetPeriods>(fake),
        jobs_of::<MatchTransactionsToForecast>(fake),
        listener_job_of::<MatchTransactionToForecast>(fake, "App\\Listeners\\MatchTransactionToForecast"),
        jobs_of::<SendMonthlySummaryEmailJob>(fake),
        jobs_of::<SendAchievementsEmailJob>(fake),
        jobs_of::<SendAiConsentFollowUpEmailJob>(fake),
        jobs_of::<SendWelcomeEmailJob>(fake),
        jobs_of::<SendOnboardingReminderEmailJob>(fake),
        jobs_of::<SendImportHelpEmailJob>(fake),
        jobs_of::<SendFeedbackEmailJob>(fake),
        jobs_of::<SendPromoCodeEmailJob>(fake),
        jobs_of::<SendPaywallFollowUpEmailJob>(fake),
        jobs_of::<SendInactiveNoBankEmailJob>(fake),
        jobs_of::<SendInactiveBankedEmailJob>(fake),
        jobs_of::<SendBankReconnectEmailJob>(fake),
        jobs_of::<SendConnectionExpiringEmailJob>(fake),
        jobs_of::<SendPaymentFailedEmailJob>(fake),
        jobs_of::<SendPaymentActionRequiredEmailJob>(fake),
        jobs_of::<SendTrialEndingEmailJob>(fake),
        jobs_of::<SendTrialEndingCanceledEmailJob>(fake),
        jobs_of::<SendAnnualRenewalEmailJob>(fake),
        jobs_of::<SendSubscriptionResumingEmailJob>(fake),
        jobs_of::<SendSubscriptionCancelledEmailJob>(fake),
        jobs_of::<CategorizeUncategorizedTransactionsJob>(fake),
        jobs_of::<CategorizeImportedTransactionsJob>(fake),
        jobs_of::<CategorizeOnboardingTransactionsJob>(fake),
        jobs_of::<GenerateRuleSuggestionsJob>(fake),
        jobs_of::<ClassifyRecurringChargesJob>(fake),
        jobs_of::<RetryTransientAiCategorizationJob>(fake),
        listener_job_of::<CategorizeTransactionWithAi>(fake, "App\\Listeners\\CategorizeTransactionWithAi"),
        jobs_of::<SendMonthlySummaryReminderEmailJob>(fake),
        jobs_of::<WarmMonthlySummaryCardsJob>(fake),
        jobs_of::<SyncAllBankingConnectionsJob>(fake),
        jobs_of::<SyncBankingConnectionJob>(fake),
        jobs_of::<SyncBinanceHistoricalBalancesJob>(fake),
        jobs_of::<SendDailyBankTransactionsSyncedEmailJob>(fake),
        jobs_of::<RecalculateHistoricalBalancesJob>(fake),
        jobs_of::<DispatchNewsletterJob>(fake),
        jobs_of::<SendNewsletterJob>(fake),
        jobs_of::<SendUpdateEmailJob>(fake),
        listener_jobs_of::<AssignTransactionToBudget>(fake, "App\\Listeners\\AssignTransactionToBudget"),
        listener_jobs_of::<reassign_updated_transaction_to_budget>(fake, "App\\Listeners\\AssignTransactionToBudget"),
        listener_jobs_of::<unassign_transaction_from_budget>(fake, "App\\Listeners\\UnassignTransactionFromBudget"),
    ]
    .concat()
}

fn events(fake: &EventFake) -> Vec<Value> {
    [
        events_of::<ProbeEvent>(fake),
        logins(fake),
        events_of::<Registered>(fake),
        events_of::<Verified>(fake),
        events_of::<PasswordReset>(fake),
        events_of::<TwoFactorAuthenticationChallenged>(fake),
        events_of::<TwoFactorAuthenticationEnabled>(fake),
        events_of::<TwoFactorAuthenticationConfirmed>(fake),
        events_of::<TwoFactorAuthenticationDisabled>(fake),
        events_of::<RecoveryCodesGenerated>(fake),
        events_of::<RecoveryCodeReplaced>(fake),
        events_of::<ValidTwoFactorAuthenticationCodeProvided>(fake),
        events_of::<TwoFactorAuthenticationFailed>(fake),
        events_of::<TransactionCreated>(fake),
        events_of::<TransactionUpdated>(fake),
        events_of::<TransactionDeleted>(fake),
        events_of::<WebhookReceived>(fake),
        events_of::<WebhookHandled>(fake),
        model_events_of::<User>(fake, "App\\Models\\User"),
    ]
    .concat()
}

/// The guard's `LoggedIn`, which it dispatches where PHP's dispatches `Login`.
fn logins(fake: &EventFake) -> Vec<Value> {
    fake.dispatched::<LoggedIn<User>>()
        .iter()
        .map(|event| {
            json!({
                "class": "Illuminate\\Auth\\Events\\Login",
                "payload": { "guard": "web", "user": payload(&event.user), "remember": event.remember },
            })
        })
        .collect()
}

/// A model's `Created`, `Updated` and `Deleted`, under the names Eloquent dispatches them by
/// (`eloquent.updated: App\Models\User`), which PHP's `Event::fake()` records too.
fn model_events_of<M: Serialize + Send + Sync + 'static>(fake: &EventFake, stored_class: &str) -> Vec<Value> {
    let record = |event: &str, model: &M| json!({ "class": format!("eloquent.{event}: {stored_class}"), "payload": payload(model) });

    let created = fake
        .dispatched::<Created<M>>()
        .into_iter()
        .map(|event| record("created", &event.model));
    let updated = fake
        .dispatched::<Updated<M>>()
        .into_iter()
        .map(|event| record("updated", &event.model));
    let deleted = fake
        .dispatched::<Deleted<M>>()
        .into_iter()
        .map(|event| record("deleted", &event.model));

    created.chain(updated).chain(deleted).collect()
}

fn mail_of<M: Mailable + PortOf + Serialize>(fake: &MailFake) -> Vec<Value> {
    let sent = fake
        .sent::<M>()
        .into_iter()
        .map(|sent| email::<M>(&sent, sent.mailable(), Value::Null));
    let queued = fake
        .queued::<M>()
        .into_iter()
        .map(|queued| email::<M>(&queued, queued.mailable(), json!(queued.queue())));

    sent.chain(queued).collect()
}

/// `queue` is `null` for an email sent straight away.
fn email<M: PortOf>(email: &Email, mailable: &impl Serialize, queue: Value) -> Value {
    json!({
        "class": M::STORED_CLASS,
        "to": addresses(email.to()),
        "cc": addresses(email.cc()),
        "bcc": addresses(email.bcc()),
        "subject": email.subject(),
        "queue": queue,
        "payload": payload(mailable),
    })
}

/// One record for each notifiable. `to` holds the mail addresses the mail channel reached.
fn notifications_of<N: PortOf + Serialize + Send + Sync + 'static>(fake: &NotificationFake) -> Vec<Value> {
    fake.sent::<N>()
        .into_iter()
        .map(|sent| {
            // A bell row reaches the user it was written for; the fake knows them by address.
            let row = sent.message::<Database>();
            let to = sent.mail().map_or_else(
                || row.map(|row| vec![row.notifiable_email.as_str()]).unwrap_or_default(),
                |email| addresses(email.to()),
            );
            let channels: Vec<&str> = [sent.mail().map(|_| "mail"), row.map(|_| "database")]
                .into_iter()
                .flatten()
                .collect();

            json!({
                "class": N::STORED_CLASS,
                "to": to,
                "channels": channels,
                "queued": sent.queued(),
                "payload": payload(sent.notification()),
            })
        })
        .collect()
}

fn jobs_of<J: Job + PortOf + Serialize>(fake: &QueueFake) -> Vec<Value> {
    fake.pushed::<J>()
        .into_iter()
        .map(|pushed| {
            json!({
                "class": J::STORED_CLASS,
                "connection": pushed.connection(),
                "queue": pushed.queue(),
                "payload": payload(pushed.job()),
            })
        })
        .collect()
}

/// A queued listener's job, under the class PHP's `Queue::fake()` records it by:
/// `CallQueuedListener`, naming the listener in its payload's `class`.
fn listener_jobs_of<L>(fake: &QueueFake, listener_class: &str) -> Vec<Value>
where
    L: QueuedListener,
    L::Event: Serialize,
{
    fake.pushed::<Queued<L>>()
        .into_iter()
        .map(|pushed| {
            json!({
                "class": "Illuminate\\Events\\CallQueuedListener",
                "connection": pushed.connection(),
                "queue": pushed.queue(),
                "payload": { "class": listener_class, "method": "handle", "data": [payload(&**pushed.job())] },
            })
        })
        .collect()
}

/// A job that stands in for the queued half of a PHP listener, under the class PHP's
/// `Queue::fake()` records the listener by: `CallQueuedListener`.
fn listener_job_of<J: Job + Serialize>(fake: &QueueFake, listener_class: &str) -> Vec<Value> {
    fake.pushed::<J>()
        .into_iter()
        .map(|pushed| {
            json!({
                "class": "Illuminate\\Events\\CallQueuedListener",
                "connection": pushed.connection(),
                "queue": pushed.queue(),
                "payload": { "class": listener_class, "method": "handle", "data": [payload(pushed.job())] },
            })
        })
        .collect()
}

fn events_of<E: PortOf + Serialize + Send + Sync + 'static>(fake: &EventFake) -> Vec<Value> {
    fake.dispatched::<E>()
        .iter()
        .map(|event| json!({ "class": E::STORED_CLASS, "payload": payload(&**event) }))
        .collect()
}

fn addresses(addresses: &[laravel::mail::Address]) -> Vec<&str> {
    addresses.iter().map(laravel::mail::Address::email).collect()
}

fn payload(value: &impl Serialize) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

//! The drip campaign's commands: the morning runs that write to readers stuck at the paywall, to
//! inactive readers and to those whose bank consent runs out or whose bank broke, whose payment failed or whose pause ends,
//! and the two that write to someone by hand: `email:test-scheduled-drip`, which queues the onboarding
//! campaign, and `email:subscription-cancelled`.

use std::time::Duration;

use laravel::console::{Console, command};
use laravel::db::{self, Condition};
use laravel::model::Relation;
use laravel::str::Uuid;
use laravel::time::ToSpan;

use crate::config::accounts::Accounts;
use crate::config::mail::DripEmails;
use crate::enums::{BankingConnectionStatus, BankingProvider, DripEmailType, DunningStep};
use crate::jobs::drip::{
    SendBankReconnectEmailJob, SendConnectionExpiringEmailJob, SendFeedbackEmailJob, SendImportHelpEmailJob,
    SendInactiveBankedEmailJob, SendInactiveNoBankEmailJob, SendOnboardingReminderEmailJob,
    SendPaywallFollowUpEmailJob, SendPromoCodeEmailJob, SendSubscriptionCancelledEmailJob,
    SendSubscriptionResumingEmailJob, SendWelcomeEmailJob,
};
use crate::models::concerns::SoftDeletes;
use crate::models::subscription::{BILLING_STATUSES, stripe_status};
use crate::models::{BankingConnection, EXPIRY_WARNING_DAYS, FailedInvoice, Subscription, User, UserMailLog};
use crate::services::dunning;
use crate::support::dates::{app_date, utc};
use crate::support::{email, php_str};

/// The onboarding campaign's emails, which `--force` forgets were sent.
const ONBOARDING_EMAILS: [DripEmailType; 5] = [
    DripEmailType::Welcome,
    DripEmailType::OnboardingReminder,
    DripEmailType::PromoCode,
    DripEmailType::ImportHelp,
    DripEmailType::Feedback,
];

/// The next 100 users of `audience` after the last one read: `chunkById(100)` by hand, since the
/// framework's `chunk_by_id` pages integer keys only and these are UUIDs. Nothing once they run out.
async fn next_users(audience: &Condition, after: &mut Option<Uuid>) -> laravel::Result<Option<Vec<User>>> {
    let page = after.map_or_else(|| audience.clone(), |id| audience.clone() & User::id.gt(id));
    let users = User::query().filter(page).order_by(User::id).limit(100).get().await?;
    *after = users.last().map(|user| user.id);

    Ok(after.is_some().then_some(users))
}

/// Queue the paywall follow-up email for users who completed onboarding yesterday, saw the paywall and did not subscribe
// @parity command:email:paywall-follow-up
#[command("email:paywall-follow-up")]
pub async fn send_paywall_follow_up_emails(console: &mut Console) -> laravel::Result<()> {
    if !DripEmails::enabled().await? {
        console.info("Drip emails are disabled. Nothing to do.");
        return Ok(());
    }

    let yesterday = laravel::now().date().yesterday()?;
    let audience = User::excluding_shared_accounts(&Accounts::current().await?)
        & User::not_deleted()
        & db::Condition::from(db::raw!("date(users.onboarded_at) = {yesterday}"))
        & User::paywall_seen_at.is_not_null()
        & !User::mail_logs.exists_where(UserMailLog::email_type.eq(DripEmailType::PaywallFollowUp));
    let mut queued = 0;
    let mut after = None;
    while let Some(users) = next_users(&audience, &mut after).await? {
        for user in users {
            if !user.is_on_free_plan().await? {
                continue;
            }

            SendPaywallFollowUpEmailJob { user }.dispatch().await?;
            queued += 1;
        }
    }

    console.info(format!("Queued {queued} paywall follow-up email(s)."));

    Ok(())
}

/// Test the scheduled drip email campaign for a specific user
// @parity command:email:test-scheduled-drip
#[command("email:test-scheduled-drip")]
pub async fn test_scheduled_drip_email(
    email: String,
    /// Delete existing mail logs for this user
    #[arg(long)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let Some(user) = User::query()
        .filter(User::email.eq(&email) & User::not_deleted())
        .first()
        .await?
    else {
        console.error(format!("User with email '{email}' not found."));
        return Ok(1);
    };

    if force {
        let deleted = UserMailLog::query()
            .filter(UserMailLog::user_id.eq(user.id) & UserMailLog::email_type.is_in(ONBOARDING_EMAILS))
            .delete()
            .await?;
        if deleted > 0 {
            console.info(format!("Deleted {deleted} mail log(s) for user '{email}'."));
        }
    }

    console.info(format!("Scheduling drip emails for user '{email}'..."));

    SendWelcomeEmailJob { user: user.clone() }
        .dispatch()
        .delay(30.minutes())
        .await?;
    SendOnboardingReminderEmailJob { user: user.clone() }
        .dispatch()
        .delay(1.days())
        .await?;
    SendPromoCodeEmailJob { user: user.clone() }
        .dispatch()
        .delay(1.days())
        .await?;
    SendImportHelpEmailJob { user: user.clone() }
        .dispatch()
        .delay(1.days())
        .await?;
    SendFeedbackEmailJob { user }.dispatch().delay(5.days()).await?;

    console.info("Drip emails have been scheduled successfully!");
    console.new_line();
    let now = laravel::now().timestamp();
    let at = |offset: laravel::time::Span| (now + offset).strftime("%Y-%m-%d %H:%M:%S").to_string();
    console.table(
        ["Email Type", "Scheduled For"],
        [
            ["Welcome".to_owned(), at(30.minutes())],
            ["Onboarding Reminder".to_owned(), at(24.hours())],
            ["Promo Code".to_owned(), at(24.hours())],
            ["Import Help".to_owned(), at(24.hours())],
            ["Feedback".to_owned(), at(120.hours())],
        ],
    );

    Ok(0)
}

/// Which inactive readers an `email:inactive-*` command writes to (`SendInactiveUserEmailsCommand`).
#[derive(Clone, Copy)]
enum Dormancy {
    /// A week since the last visit, with no bank connected.
    NoBank,
    /// Two weeks since the last visit, with a bank connected: a connected bank keeps the numbers
    /// fresh on its own, so a quiet week is normal and only a second one reads as drifting away.
    Banked,
}

impl Dormancy {
    const fn days(self) -> i64 {
        match self {
            Self::NoBank => 7,
            Self::Banked => 14,
        }
    }

    const fn email_type(self) -> DripEmailType {
        match self {
            Self::NoBank => DripEmailType::InactiveNoBank,
            Self::Banked => DripEmailType::InactiveBanked,
        }
    }

    fn audience(self) -> Condition {
        match self {
            Self::NoBank => !User::with_bank_connected(),
            Self::Banked => User::with_bank_connected(),
        }
    }

    /// Only readers still being billed, on a trial or a live plan, get the banked recap: someone
    /// in a grace period has cancelled already.
    async fn is_eligible(self, user: &User) -> laravel::Result<bool> {
        match self {
            Self::NoBank => Ok(true),
            Self::Banked => user.has_active_subscription_or_trial().await,
        }
    }

    async fn dispatch(self, user: User, dormant_on: String) -> laravel::Result<()> {
        match self {
            Self::NoBank => SendInactiveNoBankEmailJob { user, dormant_on }.dispatch().await?,
            Self::Banked => SendInactiveBankedEmailJob { user, dormant_on }.dispatch().await?,
        };

        Ok(())
    }
}

/// `SendInactiveUserEmailsCommand::handle()`: onboarded readers whose last visit was exactly the
/// dormancy's days ago and who haven't had its email for that episode. Matching the exact day
/// means each episode triggers a single email.
async fn send_inactive_user_emails(dormancy: Dormancy, console: &mut Console) -> laravel::Result<()> {
    if !DripEmails::enabled().await? {
        console.info("Drip emails are disabled. Nothing to do.");
        return Ok(());
    }

    let dormant_on = laravel::now().date().saturating_sub(dormancy.days().days()).to_string();
    let email_type = dormancy.email_type();
    let audience = User::excluding_shared_accounts(&Accounts::current().await?)
        & User::not_deleted()
        & User::onboarded_at.is_not_null()
        & db::Condition::from(db::raw!("date(users.last_active_at) = {dormant_on}"))
        & dormancy.audience()
        & !User::mail_logs.exists_where(
            UserMailLog::email_type.eq(email_type) & UserMailLog::email_identifier.eq(dormant_on.clone()),
        );

    let mut queued = 0;
    let mut after = None;
    while let Some(users) = next_users(&audience, &mut after).await? {
        for user in users {
            if !dormancy.is_eligible(&user).await? {
                continue;
            }

            dormancy.dispatch(user, dormant_on.clone()).await?;
            queued += 1;
        }
    }

    console.info(format!("Queued {queued} {} email(s).", email_type.as_str()));

    Ok(())
}

/// Queue the re-engagement email for onboarded users with no bank connected who last used the app a week ago
// @parity command:email:inactive-no-bank
#[command("email:inactive-no-bank")]
pub async fn send_inactive_no_bank_emails(console: &mut Console) -> laravel::Result<()> {
    send_inactive_user_emails(Dormancy::NoBank, console).await
}

/// Queue the "while you were away" recap for Standard users with a bank connected who last used the app two weeks ago
// @parity command:email:inactive-banked
#[command("email:inactive-banked")]
pub async fn send_inactive_banked_emails(console: &mut Console) -> laravel::Result<()> {
    send_inactive_user_emails(Dormancy::Banked, console).await
}

/// Warn users whose bank consent runs out within the week so they can renew it before syncing breaks
///
/// The whole window rather than the day exactly a week out: a missed run must not cost the reader
/// their warning, and the job keys its log on the consent window, so queueing it again every day is
/// free. Consents already expired are left to the sync, which marks and emails them itself.
// @parity command:email:connection-expiring
#[command("email:connection-expiring")]
pub async fn send_connection_expiring_emails(console: &mut Console) -> laravel::Result<()> {
    if !DripEmails::enabled().await? {
        console.info("Drip emails are disabled. Nothing to do.");
        return Ok(());
    }

    let now = laravel::now();
    let warning_ends = now.saturating_add(EXPIRY_WARNING_DAYS.days()).timestamp();
    let readers = User::excluding_shared_accounts(&Accounts::current().await?) & User::not_deleted();
    let expiring = BankingConnection::not_deleted()
        & BankingConnection::provider.eq(BankingProvider::EnableBanking)
        & BankingConnection::status.eq(BankingConnectionStatus::Active)
        & BankingConnection::valid_until.gt(now.timestamp())
        & BankingConnection::valid_until.lt(warning_ends)
        & BankingConnection::user.exists_where(readers);

    let mut queued = 0;
    let mut after: Option<Uuid> = None;
    loop {
        let page = after.map_or_else(
            || expiring.clone(),
            |id| expiring.clone() & BankingConnection::id.gt(id),
        );
        let connections = BankingConnection::query()
            .filter(page)
            .order_by(BankingConnection::id)
            .limit(100)
            .get()
            .await?;
        let Some(last) = connections.last() else {
            break;
        };
        after = Some(last.id);

        for banking_connection in connections {
            let Some(user) = User::find(banking_connection.user_id).await? else {
                continue;
            };
            SendConnectionExpiringEmailJob {
                user,
                banking_connection,
            }
            .dispatch()
            .await?;
            queued += 1;
        }
    }

    console.info(format!("Queued {queued} connection-expiring email(s)."));

    Ok(())
}

/// How many days late a reminder may still go out, so a missed run, or a connection the sync only
/// flagged late, doesn't cost the user theirs. It is also why the schedule never reaches a connection
/// broken long before the reminders shipped: those are `email:bank-reconnect-backfill`'s.
const RECONNECT_CATCH_UP_DAYS: i64 = 7;

/// Remind users whose bank connection broke 3 and 10 days ago, and is still broken, to reconnect it
///
/// It queues the same connections every day of the catch-up window: the job drops what it already sent.
// @parity command:email:bank-reconnect
#[command("email:bank-reconnect")]
pub async fn send_bank_reconnect_emails(console: &mut Console) -> laravel::Result<()> {
    if !DripEmails::enabled().await? {
        console.info("Drip emails are disabled. Nothing to do.");
        return Ok(());
    }

    let now = laravel::now().timestamp();
    let awaiting = BankingConnection::awaiting_reconnect_reminder(&Accounts::current().await?);
    let by_step = SendBankReconnectEmailJob::REMINDER_DAYS
        .into_iter()
        .map(|after_days| {
            let due = awaiting.clone()
                & BankingConnection::broken_at.le(now - (after_days * 24).hours())
                & BankingConnection::broken_at.gt(now - ((after_days + RECONNECT_CATCH_UP_DAYS) * 24).hours());

            (after_days, due)
        })
        .collect();
    let jobs = SendBankReconnectEmailJob::per_user(by_step).await?;
    let queued = jobs.len();
    for job in jobs {
        job.dispatch().await?;
    }

    console.info(format!(
        "Dispatched {queued} bank-reconnect job(s); each drops what was already sent."
    ));

    Ok(())
}

/// One-off: send the bank-reconnect reminder to users whose connection broke more than 10 days ago
///
/// Run by hand and never scheduled: these were already broken for longer than the last step when the
/// reminders shipped, so the daily run never reaches them. It sends the last step's email, so running
/// it twice sends nothing new.
// @parity command:email:bank-reconnect-backfill
#[command("email:bank-reconnect-backfill")]
pub async fn send_bank_reconnect_backfill(
    /// Print how many emails would go out without sending any
    #[arg(long)]
    dry_run: bool,
    console: &mut Console,
) -> laravel::Result<()> {
    if !DripEmails::enabled().await? {
        console.info("Drip emails are disabled. Nothing to do.");
        return Ok(());
    }

    let [_, after_days] = SendBankReconnectEmailJob::REMINDER_DAYS;
    let broken = BankingConnection::awaiting_reconnect_reminder(&Accounts::current().await?)
        & BankingConnection::broken_at.le(laravel::now().timestamp() - (after_days * 24).hours());
    let candidates = BankingConnection::query().filter(broken.clone()).count().await?;
    let (mut emails, mut covered) = (0, 0);

    for job in SendBankReconnectEmailJob::per_user(vec![(after_days, broken)]).await? {
        if !job.would_send().await? {
            continue;
        }

        emails += 1;
        covered += job.due_connections().await?.len();
        if !dry_run {
            job.dispatch().await?;
        }
    }

    console.info(format!(
        "Broken for more than {after_days} days and not reconnected: {candidates} connection(s)."
    ));
    console.info(if dry_run {
        format!("Would queue {emails} email(s) covering {covered} connection(s). Dry run: nothing was sent.")
    } else {
        format!("Queued {emails} email(s) covering {covered} connection(s).")
    });

    Ok(())
}

/// Stripe gives up after three weeks; a row still open well past that missed the webhook that closed
/// it and is not worth an email.
const DUNNING_GIVES_UP_AFTER_DAYS: i32 = 30;

/// Remind users whose subscription payment failed, on days 3, 7 and 14 of Stripe's retries
///
/// Everything comes from the rows the webhooks keep up to date, so the run never asks Stripe. The
/// job checks the invoice and subscription again and drops a step it already sent.
// @parity command:email:payment-failed-reminders
#[command("email:payment-failed-reminders")]
pub async fn send_payment_failed_reminders(console: &mut Console) -> laravel::Result<()> {
    if !DripEmails::enabled().await? {
        console.info("Drip emails are disabled. Nothing to do.");
        return Ok(());
    }

    let now = laravel::now().timestamp();
    let today = app_date(now);
    let first_reminder = DunningStep::Reminder.days_after_failure();
    let failed_before = utc(today.saturating_sub((first_reminder - 1).days()).at(0, 0, 0, 0));
    let readers = User::excluding_shared_accounts(&Accounts::current().await?) & User::not_deleted();
    let invoices = FailedInvoice::query()
        .filter(
            FailedInvoice::open()
                & FailedInvoice::first_failed_at.lt(failed_before)
                & FailedInvoice::first_failed_at.gt(now - (DUNNING_GIVES_UP_AFTER_DAYS * 24).hours())
                & FailedInvoice::subscription.exists_where(
                    Subscription::stripe_status.is_in(BILLING_STATUSES) & Subscription::ends_at.is_null(),
                )
                & FailedInvoice::user.exists_where(readers),
        )
        .order_by(FailedInvoice::id)
        .get()
        .await?;

    let mut queued = 0;
    for invoice in invoices {
        // Calendar days, so a failure late in the day is not reminded a day later than one in the
        // morning.
        let days = (today - app_date(invoice.first_failed_at)).get_days();
        let (Some(step), Some(user)) = (
            DunningStep::reminder_due_after(days),
            User::find(invoice.user_id).await?,
        ) else {
            continue;
        };

        dunning::queue_email(invoice, user, step, Duration::ZERO).await?;
        queued += 1;
    }

    console.info(format!("Queued {queued} payment-failed reminder(s)."));

    Ok(())
}

/// How long before a pause ends the user hears about the charge.
const RESUMING_WARNING_DAYS: i32 = 3;

/// Warn users whose paused plan resumes within three days, with the date and the amount charged
///
/// The whole window rather than the one day three days out, so that a missed run never costs the
/// warning: the job sends one per pause. A plan set to cancel is left out, as nothing will be charged.
// @parity command:email:subscription-resuming
#[command("email:subscription-resuming")]
pub async fn send_subscription_resuming_emails(console: &mut Console) -> laravel::Result<()> {
    if !DripEmails::enabled().await? {
        console.info("Drip emails are disabled. Nothing to do.");
        return Ok(());
    }

    let now = laravel::now().timestamp();
    let readers = User::excluding_shared_accounts(&Accounts::current().await?) & User::not_deleted();
    let resuming = Subscription::query()
        .filter(
            Subscription::r#type.eq("default")
                & Subscription::ends_at.is_null()
                & Subscription::stripe_status.eq(stripe_status::ACTIVE)
                & Subscription::pause_starts_at.is_not_null()
                & Subscription::pause_resumes_at.gt(now)
                & Subscription::pause_resumes_at.le(now + (RESUMING_WARNING_DAYS * 24).hours())
                & Subscription::user.exists_where(readers),
        )
        .order_by(Subscription::id)
        .get()
        .await?;

    let mut queued = 0;
    for subscription in resuming {
        let (Some(resumes_at), Some(user)) = (subscription.pause_resumes_at, User::find(subscription.user_id).await?)
        else {
            continue;
        };
        // A seeded subscription has nothing in Stripe to charge.
        if user.cannot_use_stripe().await? {
            continue;
        }

        SendSubscriptionResumingEmailJob {
            user,
            subscription,
            resumes_at,
        }
        .dispatch()
        .await?;
        queued += 1;
    }

    console.info(format!("Queued {queued} subscription-resuming email(s)."));

    Ok(())
}

/// Send the subscription cancellation email to one or more users (the win-back offer if they ever paid, the no-discount note otherwise)
// @parity command:email:subscription-cancelled
#[command("email:subscription-cancelled")]
pub async fn send_subscription_cancelled_emails(
    /// Comma-separated list of user emails
    emails: String,
    console: &mut Console,
) -> laravel::Result<()> {
    let mut results = Vec::new();
    for address in emails.split(',').map(php_str::trim) {
        results.push([address.to_owned(), queue_cancelled_email(address).await?.to_owned()]);
    }

    let queued = results.iter().filter(|[_, status]| status == QUEUED).count();
    console.table(["Email", "Status"], results);
    console.new_line();
    console.info(format!("Queued {queued} email(s) for sending."));

    Ok(())
}

const QUEUED: &str = "Queued";

/// Queues the email to the user at `address`, saying so or why not.
async fn queue_cancelled_email(address: &str) -> laravel::Result<&'static str> {
    if !email::is_valid(address) {
        return Ok("Invalid email format");
    }
    let Some(user) = User::query()
        .filter(User::email.eq(address) & User::not_deleted())
        .with(User::setting)
        .first()
        .await?
    else {
        return Ok("User not found");
    };
    if let Some(reason) = SendSubscriptionCancelledEmailJob::ineligibility_reason(&user).await? {
        return Ok(reason);
    }

    SendSubscriptionCancelledEmailJob { user }.dispatch().await?;

    Ok(QUEUED)
}

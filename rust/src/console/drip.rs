//! The drip campaign's commands: the paywall follow-up the scheduler runs every morning, and
//! `email:test-scheduled-drip`, which queues the onboarding campaign for one user by hand.

use laravel::console::{Console, command};
use laravel::db;
use laravel::model::Relation;
use laravel::str::Uuid;
use laravel::time::ToSpan;

use crate::config::accounts::Accounts;
use crate::config::mail::DripEmails;
use crate::enums::DripEmailType;
use crate::jobs::drip::{
    SendFeedbackEmailJob, SendImportHelpEmailJob, SendOnboardingReminderEmailJob, SendPaywallFollowUpEmailJob,
    SendPromoCodeEmailJob, SendWelcomeEmailJob,
};
use crate::models::concerns::SoftDeletes;
use crate::models::{User, UserMailLog};

/// The onboarding campaign's emails, which `--force` forgets were sent.
const ONBOARDING_EMAILS: [DripEmailType; 5] = [
    DripEmailType::Welcome,
    DripEmailType::OnboardingReminder,
    DripEmailType::PromoCode,
    DripEmailType::ImportHelp,
    DripEmailType::Feedback,
];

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
    // `chunkById(100)` by hand: the framework's `chunk_by_id` pages integer keys only, and these are UUIDs.
    let mut after: Option<Uuid> = None;
    loop {
        let page = after.map_or_else(|| audience.clone(), |id| audience.clone() & User::id.gt(id));
        let users = User::query().filter(page).order_by(User::id).limit(100).get().await?;
        let Some(last) = users.last() else {
            break;
        };
        after = Some(last.id);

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

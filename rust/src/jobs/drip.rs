//! The drip email jobs (`App\Jobs\Drip`): [`deliver`] is what `SendDripEmailJob::handle()` does for
//! every one of them, and below it the onboarding campaign, the paywall follow-up, the inactive
//! readers' two, the bank consent warning, the AI consent follow-up, the monthly summary's two,
//! the day's medals and the two about a payment that failed.
//!
//! The queue reads a job's models again when it runs, as PHP's `SerializesModels` does, so a
//! summary whose analysis was written in between is sent with it; one whose row is gone fails the
//! job at once (`fail_when_missing_models`), like PHP's `ModelNotFoundException`.

use laravel::mail::{self, Mailable};
use laravel::model::{create, update};
use laravel::notification;
use laravel::queue::{Attempt, Job, Queueable, job};
use laravel::str::Uuid;
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde::Serialize;

use crate::enums::{DripEmailType, DunningStep};
use crate::mail::drip::{
    AchievementsEmail, AiConsentFollowUpEmail, ConnectionExpiringEmail, FeedbackEmail, ImportHelpEmail,
    InactiveBankedEmail, InactiveNoBankEmail, MonthlySummaryEmail, MonthlySummaryReminderEmail,
    OnboardingReminderEmail, PaymentActionRequiredEmail, PaymentFailedEmail, PaywallFollowUpEmail, PromoCodeEmail,
    WelcomeEmail,
};
use crate::models::concerns::SoftDeletes;
use crate::models::subscription::stripe_status;
use crate::models::{
    Achievement, BankingConnection, FailedInvoice, MonthlySummary, Space, Transaction, User, UserMailLog,
};
use crate::notifications::MonthlySummaryReady;
use crate::parity::PortOf;
use crate::queue::EMAILS;
use crate::services::ai::client;
use crate::services::monthly_summary::{analysis, analysis_eligible, card};
use crate::services::while_away_recap;
use crate::support::dates::app_date;

/// Days a nudge email silences the other nudges for.
const NUDGE_COOLDOWN_DAYS: i64 = 5;

/// What tells one drip email from another: `SendDripEmailJob`'s abstract and overridable methods.
pub(crate) trait DripEmail {
    type Mail: Mailable + Serialize;

    fn email_type(&self) -> DripEmailType;

    /// The dedupe key stored with the type: one per user ever, unless the email overrides it with
    /// a per-send value.
    fn email_identifier(&self) -> String {
        self.email_type().as_str().to_owned()
    }

    /// Checks beyond the shared "can receive" and "not already sent" guards.
    async fn should_send(&self, user: &User) -> laravel::Result<bool>;

    /// The last guard, once every other one has passed: an email may hold its job here, releasing
    /// it, instead of answering. Most never do.
    async fn settled(&self, _user: &User, _attempt: &Attempt) -> laravel::Result<bool> {
        Ok(true)
    }

    /// The mail to send. It may do the email's own side effects too, as PHP's `buildMail()` does:
    /// it runs once every guard has passed, just before the mail is queued.
    async fn build_mail(&self, user: &User) -> laravel::Result<Self::Mail>;
}

/// `SendDripEmailJob::handle()`: the email, unless the reader can't receive it, already has it, was
/// nudged by another email in the last days, switched its category off or the email itself
/// declines; then the send is logged so it never repeats.
///
/// # Errors
///
/// Fails when the mail can't be queued or the log can't be written.
pub(crate) async fn deliver(user: &User, email: &impl DripEmail, attempt: &Attempt) -> laravel::Result<()> {
    let mut user = user.clone();
    user.load(User::setting).await?;
    let user = &user;

    if !user.can_receive_emails().await?
        || already_sent(user, email).await?
        || muted_by_another_nudge(user, email.email_type()).await?
        || (email.email_type().is_marketing() && !user.wants_marketing_emails())
        || !email.should_send(user).await?
        || !email.settled(user, attempt).await?
    {
        return Ok(());
    }

    let mail = email.build_mail(user).await?;
    mail::to((user.email.as_str(), user.name.as_str()))
        .queue(mail)
        .on_queue(EMAILS)
        .await?;

    create!(UserMailLog {
        user_id: user.id,
        email_type: email.email_type(),
        email_identifier: email.email_identifier(),
        sent_at: laravel::now().timestamp(),
    })
    .await?;

    Ok(())
}

async fn already_sent(user: &User, email: &impl DripEmail) -> laravel::Result<bool> {
    UserMailLog::query()
        .filter(
            UserMailLog::user_id.eq(user.id)
                & UserMailLog::email_type.eq(email.email_type())
                & UserMailLog::email_identifier.eq(email.email_identifier()),
        )
        .exists()
        .await
}

/// Nudges share a cooldown, so a reader never gets two "come back and update your data" messages
/// in the same week. A nudge never silences itself: its own cadence is its identifier's business.
async fn muted_by_another_nudge(user: &User, email_type: DripEmailType) -> laravel::Result<bool> {
    if !DripEmailType::NUDGES.contains(&email_type) {
        return Ok(false);
    }
    let others: Vec<DripEmailType> = DripEmailType::NUDGES
        .into_iter()
        .filter(|nudge| *nudge != email_type)
        .collect();
    let since = laravel::now().timestamp() - (NUDGE_COOLDOWN_DAYS * 24).hours();

    UserMailLog::query()
        .filter(
            UserMailLog::user_id.eq(user.id) & UserMailLog::email_type.is_in(others) & UserMailLog::sent_at.ge(since),
        )
        .exists()
        .await
}

/// A drip job that carries nothing but its reader: the struct, its `handle()` through [`deliver`]
/// and the PHP class it ports. Its [`DripEmail`] says the rest.
macro_rules! drip_job {
    ($(#[$attribute:meta])* $name:ident => $php_class:literal) => {
        $(#[$attribute])*
        #[derive(Queueable, Serialize)]
        pub struct $name {
            pub user: User,
        }

        // The worker's `--tries=5` on `emails`, which PHP's job leaves the count to.
        #[job(queue = "emails", tries = 5, fail_when_missing_models)]
        impl $name {
            async fn handle(self, attempt: &Attempt) -> laravel::Result<()> {
                deliver(&self.user, &self, attempt).await
            }
        }

        impl PortOf for $name {
            const PHP_CLASS: &'static str = $php_class;
        }
    };
}

/// Whether the reader brought real movements in: onboarding estimates don't count.
async fn has_real_transactions(user: &User) -> laravel::Result<bool> {
    Transaction::query()
        .filter(Transaction::user_id.eq(user.id) & Transaction::not_deleted() & Transaction::without_estimates())
        .exists()
        .await
}

// @parity job:App\Jobs\Drip\SendWelcomeEmailJob
drip_job! {
    /// Half an hour after signing up (`App\Jobs\Drip\SendWelcomeEmailJob`).
    SendWelcomeEmailJob => "App\\Jobs\\Drip\\SendWelcomeEmailJob"
}

impl DripEmail for SendWelcomeEmailJob {
    type Mail = WelcomeEmail;

    fn email_type(&self) -> DripEmailType {
        DripEmailType::Welcome
    }

    async fn should_send(&self, _user: &User) -> laravel::Result<bool> {
        Ok(true)
    }

    async fn build_mail(&self, user: &User) -> laravel::Result<WelcomeEmail> {
        WelcomeEmail::new(user.clone())
    }
}

// @parity job:App\Jobs\Drip\SendOnboardingReminderEmailJob
drip_job! {
    /// A day after signing up, unless onboarding is done (`App\Jobs\Drip\SendOnboardingReminderEmailJob`).
    SendOnboardingReminderEmailJob => "App\\Jobs\\Drip\\SendOnboardingReminderEmailJob"
}

impl DripEmail for SendOnboardingReminderEmailJob {
    type Mail = OnboardingReminderEmail;

    fn email_type(&self) -> DripEmailType {
        DripEmailType::OnboardingReminder
    }

    async fn should_send(&self, user: &User) -> laravel::Result<bool> {
        Ok(!user.is_onboarded())
    }

    async fn build_mail(&self, user: &User) -> laravel::Result<OnboardingReminderEmail> {
        OnboardingReminderEmail::new(user.clone())
    }
}

// @parity job:App\Jobs\Drip\SendImportHelpEmailJob
drip_job! {
    /// A day after signing up, to an onboarded free reader with nothing real imported yet
    /// (`App\Jobs\Drip\SendImportHelpEmailJob`).
    SendImportHelpEmailJob => "App\\Jobs\\Drip\\SendImportHelpEmailJob"
}

impl DripEmail for SendImportHelpEmailJob {
    type Mail = ImportHelpEmail;

    fn email_type(&self) -> DripEmailType {
        DripEmailType::ImportHelp
    }

    async fn should_send(&self, user: &User) -> laravel::Result<bool> {
        Ok(user.is_onboarded() && !has_real_transactions(user).await? && user.is_on_free_plan().await?)
    }

    async fn build_mail(&self, user: &User) -> laravel::Result<ImportHelpEmail> {
        ImportHelpEmail::new(user.clone())
    }
}

// @parity job:App\Jobs\Drip\SendFeedbackEmailJob
drip_job! {
    /// Five days after signing up, to a free reader (`App\Jobs\Drip\SendFeedbackEmailJob`).
    SendFeedbackEmailJob => "App\\Jobs\\Drip\\SendFeedbackEmailJob"
}

impl DripEmail for SendFeedbackEmailJob {
    type Mail = FeedbackEmail;

    fn email_type(&self) -> DripEmailType {
        DripEmailType::Feedback
    }

    async fn should_send(&self, user: &User) -> laravel::Result<bool> {
        user.is_on_free_plan().await
    }

    async fn build_mail(&self, user: &User) -> laravel::Result<FeedbackEmail> {
        FeedbackEmail::new(user.clone())
    }
}

// @parity job:App\Jobs\Drip\SendPromoCodeEmailJob
drip_job! {
    /// The founder discount, to an onboarded free reader with real movements in
    /// (`App\Jobs\Drip\SendPromoCodeEmailJob`). Only `email:test-scheduled-drip` queues it.
    SendPromoCodeEmailJob => "App\\Jobs\\Drip\\SendPromoCodeEmailJob"
}

impl DripEmail for SendPromoCodeEmailJob {
    type Mail = PromoCodeEmail;

    fn email_type(&self) -> DripEmailType {
        DripEmailType::PromoCode
    }

    async fn should_send(&self, user: &User) -> laravel::Result<bool> {
        Ok(user.is_onboarded() && has_real_transactions(user).await? && user.is_on_free_plan().await?)
    }

    async fn build_mail(&self, user: &User) -> laravel::Result<PromoCodeEmail> {
        PromoCodeEmail::new(user.clone())
    }
}

// @parity job:App\Jobs\Drip\SendPaywallFollowUpEmailJob
drip_job! {
    /// To a free reader who saw the plans (`App\Jobs\Drip\SendPaywallFollowUpEmailJob`).
    SendPaywallFollowUpEmailJob => "App\\Jobs\\Drip\\SendPaywallFollowUpEmailJob"
}

impl DripEmail for SendPaywallFollowUpEmailJob {
    type Mail = PaywallFollowUpEmail;

    fn email_type(&self) -> DripEmailType {
        DripEmailType::PaywallFollowUp
    }

    async fn should_send(&self, user: &User) -> laravel::Result<bool> {
        Ok(user.is_on_free_plan().await? && user.has_seen_paywall())
    }

    async fn build_mail(&self, user: &User) -> laravel::Result<PaywallFollowUpEmail> {
        PaywallFollowUpEmail::new(user.clone())
    }
}

/// A drip job for one dormancy episode (`SendInactiveUserEmailJob`): keyed on the day the reader
/// was last active, and dropped if they came back between the queueing and the send.
macro_rules! inactive_user_job {
    ($(#[$attribute:meta])* $name:ident => $php_class:literal) => {
        $(#[$attribute])*
        #[derive(Queueable, Serialize)]
        pub struct $name {
            pub user: User,
            /// The `Y-m-d` the reader was last active: the episode this email belongs to.
            #[serde(rename = "dormantOn")]
            pub dormant_on: String,
        }

        // The worker's `--tries=5` on `emails`, which PHP's job leaves the count to.
        #[job(queue = "emails", tries = 5, fail_when_missing_models)]
        impl $name {
            async fn handle(self, attempt: &Attempt) -> laravel::Result<()> {
                deliver(&self.user, &self, attempt).await
            }
        }

        impl $name {
            fn is_still_dormant(&self, user: &User) -> bool {
                user.last_active_at
                    .is_some_and(|at| app_date(at).to_string() == self.dormant_on)
            }
        }

        impl PortOf for $name {
            const PHP_CLASS: &'static str = $php_class;
        }
    };
}

// @parity job:App\Jobs\Drip\SendInactiveNoBankEmailJob
inactive_user_job! {
    /// A week since the last visit, to an onboarded reader with no bank connected
    /// (`App\Jobs\Drip\SendInactiveNoBankEmailJob`), unless they turned the reminder off.
    SendInactiveNoBankEmailJob => "App\\Jobs\\Drip\\SendInactiveNoBankEmailJob"
}

impl DripEmail for SendInactiveNoBankEmailJob {
    type Mail = InactiveNoBankEmail;

    fn email_type(&self) -> DripEmailType {
        DripEmailType::InactiveNoBank
    }

    /// One email per dormancy episode rather than one ever.
    fn email_identifier(&self) -> String {
        self.dormant_on.clone()
    }

    async fn should_send(&self, user: &User) -> laravel::Result<bool> {
        Ok(self.is_still_dormant(user) && user.wants_inactive_no_bank_email() && !user.has_bank_connected().await?)
    }

    async fn build_mail(&self, user: &User) -> laravel::Result<InactiveNoBankEmail> {
        Ok(InactiveNoBankEmail { user: user.clone() })
    }
}

// @parity job:App\Jobs\Drip\SendInactiveBankedEmailJob
inactive_user_job! {
    /// Two weeks since the last visit, to a reader still being billed with a bank connected: what
    /// synced in meanwhile (`App\Jobs\Drip\SendInactiveBankedEmailJob`).
    SendInactiveBankedEmailJob => "App\\Jobs\\Drip\\SendInactiveBankedEmailJob"
}

impl DripEmail for SendInactiveBankedEmailJob {
    type Mail = InactiveBankedEmail;

    fn email_type(&self) -> DripEmailType {
        DripEmailType::InactiveBanked
    }

    /// One email per dormancy episode rather than one ever.
    fn email_identifier(&self) -> String {
        self.dormant_on.clone()
    }

    async fn should_send(&self, user: &User) -> laravel::Result<bool> {
        Ok(self.is_still_dormant(user)
            && user.has_active_subscription_or_trial().await?
            && user.has_bank_connected().await?)
    }

    async fn build_mail(&self, user: &User) -> laravel::Result<InactiveBankedEmail> {
        let since = user.last_active_at.unwrap_or_else(|| laravel::now().timestamp());

        InactiveBankedEmail::new(user.clone(), while_away_recap::recap(user, since).await?)
    }
}

/// The bank consent runs out within the week (`App\Jobs\Drip\SendConnectionExpiringEmailJob`).
// @parity job:App\Jobs\Drip\SendConnectionExpiringEmailJob
#[derive(Queueable, Serialize)]
pub struct SendConnectionExpiringEmailJob {
    pub user: User,
    #[serde(rename = "bankingConnection")]
    pub banking_connection: BankingConnection,
}

// The worker's `--tries=5` on `emails`, which PHP's job leaves the count to.
#[job(queue = "emails", tries = 5, fail_when_missing_models)]
impl SendConnectionExpiringEmailJob {
    async fn handle(self, attempt: &Attempt) -> laravel::Result<()> {
        deliver(&self.user, &self, attempt).await
    }
}

impl DripEmail for SendConnectionExpiringEmailJob {
    type Mail = ConnectionExpiringEmail;

    fn email_type(&self) -> DripEmailType {
        DripEmailType::ConnectionExpiring
    }

    /// One warning per consent window, and a fresh one when the next runs out. It is also what
    /// makes the daily command idempotent: it queues this job every day of the warning window.
    fn email_identifier(&self) -> String {
        let connection = &self.banking_connection;
        let until = connection
            .valid_until
            .map(|until| app_date(until).to_string())
            .unwrap_or_default();

        format!("{}:{until}", connection.id)
    }

    /// Checked again at send time: the reader may have renewed the consent, which pushes
    /// `valid_until` months out, or disconnected the bank.
    async fn should_send(&self, _user: &User) -> laravel::Result<bool> {
        let connection = &self.banking_connection;

        Ok(!connection.is_deleted() && connection.is_active() && connection.is_expiring_soon())
    }

    async fn build_mail(&self, user: &User) -> laravel::Result<ConnectionExpiringEmail> {
        Ok(ConnectionExpiringEmail {
            user: user.clone(),
            banking_connection: self.banking_connection.clone(),
        })
    }
}

impl PortOf for SendConnectionExpiringEmailJob {
    const PHP_CLASS: &'static str = "App\\Jobs\\Drip\\SendConnectionExpiringEmailJob";
}

/// The AI consent follow-up, two days after a deliberate opt-in
/// (`App\Jobs\Drip\SendAiConsentFollowUpEmailJob`): only while the consent still stands.
// @parity job:App\Jobs\Drip\SendAiConsentFollowUpEmailJob
#[derive(Queueable, Serialize)]
pub struct SendAiConsentFollowUpEmailJob {
    pub user: User,
}

// The worker's `--tries=5` on `emails`, which PHP's job leaves the count to.
#[job(queue = "emails", tries = 5, fail_when_missing_models)]
impl SendAiConsentFollowUpEmailJob {
    async fn handle(self, attempt: &Attempt) -> laravel::Result<()> {
        deliver(&self.user, &self, attempt).await
    }
}

impl DripEmail for SendAiConsentFollowUpEmailJob {
    type Mail = AiConsentFollowUpEmail;

    fn email_type(&self) -> DripEmailType {
        DripEmailType::AiConsentFollowUp
    }

    async fn should_send(&self, user: &User) -> laravel::Result<bool> {
        user.has_active_ai_consent().await
    }

    async fn build_mail(&self, user: &User) -> laravel::Result<AiConsentFollowUpEmail> {
        AiConsentFollowUpEmail::new(user.clone())
    }
}

impl PortOf for SendAiConsentFollowUpEmailJob {
    const PHP_CLASS: &'static str = "App\\Jobs\\Drip\\SendAiConsentFollowUpEmailJob";
}

/// Sends one frozen monthly summary (`App\Jobs\Drip\SendMonthlySummaryEmailJob`). Long, because it
/// waits on the analysis the model writes and on the one card the email carries; the screen's other
/// cards are a job of their own.
// @parity job:App\Jobs\Drip\SendMonthlySummaryEmailJob
#[derive(Queueable, Serialize)]
pub struct SendMonthlySummaryEmailJob {
    pub user: User,
    pub summary: MonthlySummary,
}

// Four holds while the model is unreachable are two hours of cover, and the fifth attempt sends
// whatever it has. A release counts as an attempt.
#[job(queue = "emails", tries = 5, timeout = 300.seconds(), fail_when_missing_models)]
impl SendMonthlySummaryEmailJob {
    async fn handle(self, attempt: &Attempt) -> laravel::Result<()> {
        deliver(&self.user, &self, attempt).await
    }
}

impl DripEmail for SendMonthlySummaryEmailJob {
    type Mail = MonthlySummaryEmail;

    fn email_type(&self) -> DripEmailType {
        DripEmailType::MonthlySummary
    }

    /// One report per reader, space and month.
    fn email_identifier(&self) -> String {
        format!("{}:{}", self.summary.period, self.summary.space_id)
    }

    async fn should_send(&self, user: &User) -> laravel::Result<bool> {
        Ok(user.wants_monthly_summary_email())
    }

    /// `analysisIsSettled()`: writes the analysis, and says whether the report can go out yet. A
    /// reader entitled to one whose model can't be reached gets the report held for half an hour
    /// rather than an analysis-less one; the last permitted attempt sends it with the "we could not
    /// write it" block, and reports the outage then, once.
    async fn settled(&self, user: &User, attempt: &Attempt) -> laravel::Result<bool> {
        if !analysis::enabled().await? || !analysis_eligible(user).await? {
            return Ok(true);
        }

        match analysis::write(&mut self.summary.clone(), user).await {
            Ok(_) => Ok(true),
            Err(error) if client::is_transient(&error) => {
                if attempt.number() >= <Self as Job>::options().tries.unwrap_or(1) {
                    laravel::report(error);
                    return Ok(true);
                }
                attempt.release(30.minutes());
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }

    /// The email, with the one card it carries drawn in the reader's language; then the rest of
    /// the screen's cards queued, the bell rung once and the summary marked sent.
    async fn build_mail(&self, user: &User) -> laravel::Result<MonthlySummaryEmail> {
        let pro = analysis_eligible(user).await?;
        let language = user.preferred_locale();
        let mail = MonthlySummaryEmail::new(
            user.clone(),
            self.summary.clone(),
            // Written by `settled`, or given up on there.
            self.written_analysis(pro).await?,
            card::primary_card_url(&self.summary, language, pro).await,
            pro,
            space_name(user, &self.summary).await?,
        )
        .await?;

        WarmMonthlySummaryCardsJob {
            summary: self.summary.clone(),
            pro,
        }
        .dispatch()
        .await?;

        if !MonthlySummaryReady::rang_for(user, &self.summary).await? {
            notification::to(user)
                .send(MonthlySummaryReady {
                    summary: self.summary.clone(),
                })
                .await?;
        }

        update!(MonthlySummary::query().filter(MonthlySummary::id.eq(self.summary.id)) {
            sent_at: Some(laravel::now().timestamp()),
        })
        .await?;

        Ok(mail)
    }
}

impl SendMonthlySummaryEmailJob {
    /// The analysis as the summary holds it now: `settled` may have just written it, for a reader
    /// entitled to one.
    async fn written_analysis(&self, pro: bool) -> laravel::Result<Option<String>> {
        if self.summary.ai_analysis.is_some() || !pro {
            return Ok(self.summary.ai_analysis.clone());
        }

        Ok(MonthlySummary::find(self.summary.id)
            .await?
            .and_then(|summary| summary.ai_analysis))
    }
}

impl PortOf for SendMonthlySummaryEmailJob {
    const PHP_CLASS: &'static str = "App\\Jobs\\Drip\\SendMonthlySummaryEmailJob";
}

/// The space is named only when the reader can see more than one: with a single space the label
/// would be a word nobody asked about.
async fn space_name(user: &User, summary: &MonthlySummary) -> laravel::Result<Option<String>> {
    let spaces = user.accessible_spaces().await?;
    if spaces.len() < 2 {
        return Ok(None);
    }

    Ok(Space::find(summary.space_id).await?.map(|space| space.name))
}

/// The nudge on the first day of the window when a reader's month isn't ready
/// (`App\Jobs\Drip\SendMonthlySummaryReminderEmailJob`). A nudge, so the shared cooldown applies.
// @parity job:App\Jobs\Drip\SendMonthlySummaryReminderEmailJob
#[derive(Queueable, Serialize)]
pub struct SendMonthlySummaryReminderEmailJob {
    pub user: User,
    /// `Y-m` of the month waiting to be reported.
    pub period: String,
    /// `Y-m-d` of the day it goes out regardless.
    pub deadline: String,
}

// The worker's `--tries=5` on `emails`, which PHP's job leaves the count to.
#[job(queue = "emails", tries = 5, fail_when_missing_models)]
impl SendMonthlySummaryReminderEmailJob {
    async fn handle(self, attempt: &Attempt) -> laravel::Result<()> {
        deliver(&self.user, &self, attempt).await
    }
}

impl DripEmail for SendMonthlySummaryReminderEmailJob {
    type Mail = MonthlySummaryReminderEmail;

    fn email_type(&self) -> DripEmailType {
        DripEmailType::MonthlySummaryReminder
    }

    fn email_identifier(&self) -> String {
        self.period.clone()
    }

    async fn should_send(&self, user: &User) -> laravel::Result<bool> {
        Ok(user.wants_monthly_summary_email())
    }

    async fn build_mail(&self, user: &User) -> laravel::Result<MonthlySummaryReminderEmail> {
        let parse = |day: String| {
            day.parse::<Date>()
                .map_err(|error| laravel::Error::msg(format!("Unreadable date `{day}`: {error}")))
        };

        MonthlySummaryReminderEmail::new(
            user.clone(),
            parse(format!("{}-01", self.period))?,
            // `Carbon::parse()` takes a date-time too; the day is what the reminder names.
            parse(self.deadline.chars().take(10).collect())?,
        )
    }
}

impl PortOf for SendMonthlySummaryReminderEmailJob {
    const PHP_CLASS: &'static str = "App\\Jobs\\Drip\\SendMonthlySummaryReminderEmailJob";
}

/// Draws the rest of a month's cards, off the send (`App\Jobs\WarmMonthlySummaryCardsJob`), in the
/// reader's language: the copy is baked into the picture. One attempt: whatever it leaves undrawn
/// is drawn the first time somebody asks for it.
// @parity job:App\Jobs\WarmMonthlySummaryCardsJob
#[derive(Queueable, Serialize)]
pub struct WarmMonthlySummaryCardsJob {
    pub summary: MonthlySummary,
    pub pro: bool,
}

#[job(queue = "cards", tries = 1, timeout = 600.seconds(), fail_when_missing_models)]
impl WarmMonthlySummaryCardsJob {
    async fn handle(self) -> laravel::Result<()> {
        let owner = User::find_or_fail(self.summary.user_id).await?;

        card::prepare(&self.summary, owner.preferred_locale(), self.pro).await
    }
}

impl PortOf for WarmMonthlySummaryCardsJob {
    const PHP_CLASS: &'static str = "App\\Jobs\\WarmMonthlySummaryCardsJob";
}

/// The one email a sweep can produce (`App\Jobs\Drip\SendAchievementsEmailJob`). Keyed on the day,
/// so however often a sweep runs, that day's medals are announced once; the ids travel rather than
/// the rows, so a medal deleted before the send drops out of the message.
// @parity job:App\Jobs\Drip\SendAchievementsEmailJob
#[derive(Queueable, Serialize)]
pub struct SendAchievementsEmailJob {
    pub user: User,
    #[serde(rename = "achievementIds")]
    pub achievement_ids: Vec<Uuid>,
}

// The worker's `--tries=5` on `emails`, which PHP's job leaves the count to.
#[job(queue = "emails", tries = 5, fail_when_missing_models)]
impl SendAchievementsEmailJob {
    async fn handle(self, attempt: &Attempt) -> laravel::Result<()> {
        deliver(&self.user, &self, attempt).await
    }
}

impl SendAchievementsEmailJob {
    async fn achievements(&self, user: &User) -> laravel::Result<Vec<Achievement>> {
        if self.achievement_ids.is_empty() {
            return Ok(Vec::new());
        }

        user.achievements()
            .filter(Achievement::id.is_in(self.achievement_ids.clone()))
            .order_by(Achievement::achieved_on)
            .get()
            .await
    }
}

impl DripEmail for SendAchievementsEmailJob {
    type Mail = AchievementsEmail;

    fn email_type(&self) -> DripEmailType {
        DripEmailType::AchievementsUnlocked
    }

    fn email_identifier(&self) -> String {
        laravel::now().date().to_string()
    }

    async fn should_send(&self, user: &User) -> laravel::Result<bool> {
        Ok(user.wants_achievements_email() && !self.achievements(user).await?.is_empty())
    }

    async fn build_mail(&self, user: &User) -> laravel::Result<AchievementsEmail> {
        AchievementsEmail::new(user.clone(), &self.achievements(user).await?).await
    }
}

impl PortOf for SendAchievementsEmailJob {
    const PHP_CLASS: &'static str = "App\\Jobs\\Drip\\SendAchievementsEmailJob";
}

/// A drip job about a failed invoice (`SendDunningEmailJob`): one email per invoice and step.
macro_rules! dunning_job {
    ($(#[$attribute:meta])* $name:ident => $php_class:literal) => {
        $(#[$attribute])*
        #[derive(Queueable, Serialize)]
        pub struct $name {
            pub user: User,
            pub invoice: FailedInvoice,
            pub step: DunningStep,
        }

        // The worker's `--tries=5` on `emails`, which PHP's job leaves the count to.
        #[job(queue = "emails", tries = 5, fail_when_missing_models)]
        impl $name {
            async fn handle(self, attempt: &Attempt) -> laravel::Result<()> {
                deliver(&self.user, &self, attempt).await
            }
        }

        impl PortOf for $name {
            const PHP_CLASS: &'static str = $php_class;
        }
    };
}

fn dunning_identifier(invoice: &FailedInvoice, step: DunningStep) -> String {
    format!("{}:{}", invoice.stripe_invoice_id, step.as_str())
}

/// Whether the invoice is still owed and its subscription still alive, checked at send time. The
/// first email goes out in `first_email_statuses`; a reminder only while Stripe is still retrying,
/// which is what `past_due` means, and not to someone who already chose to leave.
async fn is_still_dunned(
    invoice: &FailedInvoice,
    step: DunningStep,
    first_email_statuses: &[&str],
) -> laravel::Result<bool> {
    if !invoice.is_open() {
        return Ok(false);
    }
    let Some(subscription) = invoice.subscription().first().await? else {
        return Ok(false);
    };

    Ok(if step.is_reminder() {
        subscription.is_past_due() && !subscription.is_canceled()
    } else {
        !subscription.has_ended() && first_email_statuses.contains(&subscription.stripe_status.as_str())
    })
}

// @parity job:App\Jobs\Drip\SendPaymentFailedEmailJob
dunning_job! {
    /// The card was declined (`App\Jobs\Drip\SendPaymentFailedEmailJob`).
    SendPaymentFailedEmailJob => "App\\Jobs\\Drip\\SendPaymentFailedEmailJob"
}

impl DripEmail for SendPaymentFailedEmailJob {
    type Mail = PaymentFailedEmail;

    fn email_type(&self) -> DripEmailType {
        DripEmailType::PaymentFailed
    }

    fn email_identifier(&self) -> String {
        dunning_identifier(&self.invoice, self.step)
    }

    /// Stripe reports a payment that needs the bank's confirmation as a failure too; the
    /// confirmation email covers that one, so a card never declined is not called declined. The
    /// first email waits for `past_due`, which also keeps it from a customer whose payment went
    /// through before a late failure arrived, and from an `incomplete` subscription, whose checkout
    /// shows the decline itself.
    async fn should_send(&self, _user: &User) -> laravel::Result<bool> {
        Ok(self.invoice.action_required_at.is_none()
            && is_still_dunned(&self.invoice, self.step, &[stripe_status::PAST_DUE]).await?)
    }

    async fn build_mail(&self, user: &User) -> laravel::Result<PaymentFailedEmail> {
        Ok(PaymentFailedEmail {
            user: user.clone(),
            invoice: self.invoice.clone(),
            step: self.step,
        })
    }
}

// @parity job:App\Jobs\Drip\SendPaymentActionRequiredEmailJob
dunning_job! {
    /// The bank holds the payment for a 3D Secure confirmation
    /// (`App\Jobs\Drip\SendPaymentActionRequiredEmailJob`).
    SendPaymentActionRequiredEmailJob => "App\\Jobs\\Drip\\SendPaymentActionRequiredEmailJob"
}

impl DripEmail for SendPaymentActionRequiredEmailJob {
    type Mail = PaymentActionRequiredEmail;

    fn email_type(&self) -> DripEmailType {
        DripEmailType::PaymentActionRequired
    }

    fn email_identifier(&self) -> String {
        dunning_identifier(&self.invoice, self.step)
    }

    /// A renewal the bank holds leaves the subscription `past_due`; a first payment held outside
    /// checkout leaves it `incomplete`, and either way only the customer can release it.
    async fn should_send(&self, _user: &User) -> laravel::Result<bool> {
        let statuses = [stripe_status::PAST_DUE, stripe_status::INCOMPLETE];

        is_still_dunned(&self.invoice, self.step, &statuses).await
    }

    async fn build_mail(&self, user: &User) -> laravel::Result<PaymentActionRequiredEmail> {
        Ok(PaymentActionRequiredEmail {
            user: user.clone(),
            invoice: self.invoice.clone(),
            step: self.step,
        })
    }
}

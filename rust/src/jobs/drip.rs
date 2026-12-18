//! The drip email jobs (`App\Jobs\Drip`): [`deliver`] is what `SendDripEmailJob::handle()` does for
//! every one of them, and below it the AI consent follow-up and the monthly summary's two.
//!
//! The queue reads a job's models again when it runs, as PHP's `SerializesModels` does, so a
//! summary whose analysis was written in between is sent with it; one whose row is gone fails the
//! job at once (`fail_when_missing_models`), like PHP's `ModelNotFoundException`.

use laravel::mail::{self, Mailable};
use laravel::model::{create, update};
use laravel::notification;
use laravel::queue::{Attempt, Job, Queueable, job};
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde::Serialize;

use crate::enums::DripEmailType;
use crate::mail::drip::{AiConsentFollowUpEmail, MonthlySummaryEmail, MonthlySummaryReminderEmail};
use crate::models::{MonthlySummary, Space, User, UserMailLog};
use crate::notifications::MonthlySummaryReady;
use crate::parity::PortOf;
use crate::queue::EMAILS;
use crate::services::ai::client;
use crate::services::monthly_summary::{analysis, analysis_eligible, card};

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

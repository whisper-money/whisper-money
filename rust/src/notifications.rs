//! The notifications the PHP app sends, each with the PHP class it ports, their mail in Laravel's
//! markdown layout ([`crate::mail::markdown`]).

use laravel::db;
use laravel::mail::Message;
use laravel::notification;
use laravel::notification::Receives;
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::{Timestamp, ToSpan};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha1::{Digest, Sha1};

use crate::config::passwords::Passwords;
use crate::enums::SavingsGoalMonthStatus;
use crate::http::handlers::auth::{email_verification, new_password};
use crate::locale::Translations;
use crate::mail::views;
use crate::models::{Achievement, MonthlySummary, SavingsGoal, User};
use crate::parity::PortOf;
use crate::services::monthly_summary::report::Report;
use crate::services::savings_goals::monthly::MonthEntry;
use crate::support::dates::now_seconds;
use crate::support::money::json_float;

/// The link to the form that resets a forgotten password: Laravel's
/// `Illuminate\Auth\Notifications\ResetPassword`, which the PHP app sends as it is.
#[derive(Clone, Debug, Serialize)]
pub struct ResetPassword {
    pub token: String,
    #[serde(skip)]
    pub expiry_minutes: i64,
}

#[notification]
impl ResetPassword {
    fn mail(&self, user: &User) -> laravel::Result<Message> {
        let url = route!(new_password::create, token = &self.token, email = &user.email)?;
        let lines = Translations::of(user.preferred_locale());
        let message = Message::new().subject(lines.get("Reset your password"));

        Ok(views::reset_password(&lines, &url, self.expiry_minutes).into_message(message, &lines))
    }
}

impl PortOf for ResetPassword {
    const STORED_CLASS: &'static str = "Illuminate\\Auth\\Notifications\\ResetPassword";
}

/// The link that verifies a new user's email address, signed and good for
/// `auth.verification.expire` minutes. It opens the public route, so it works in a browser the user
/// isn't signed in on: `App\Notifications\VerifyEmailNotification`.
#[derive(Clone, Debug, Serialize)]
pub struct VerifyEmailNotification {
    #[serde(skip)]
    pub url: String,
}

impl VerifyEmailNotification {
    /// The notification for `user`, with its link signed now.
    ///
    /// # Errors
    ///
    /// Fails when the settings can't be read or the link can't be signed (no `APP_KEY`).
    pub async fn for_user(user: &User) -> laravel::Result<Self> {
        let minutes = Passwords::current().await?.verification_expiry_minutes;
        let url = laravel::url::temporary_signed_route(
            email_verification::verify_public,
            minutes.minutes(),
            [("id", user.id.to_string()), ("hash", email_hash(&user.email))],
        )?;

        Ok(Self { url })
    }

    /// Emails `user` a link that verifies their address, unless mail can't reach them:
    /// `User::sendEmailVerificationNotification()`.
    ///
    /// # Errors
    ///
    /// Fails when the link can't be signed or the email can't be sent.
    pub async fn send_to(user: &User) -> laravel::Result<()> {
        if !user.can_receive_emails().await? {
            return Ok(());
        }

        notification::to(user).send(Self::for_user(user).await?).await
    }
}

// @parity notification:App\Notifications\VerifyEmailNotification
#[notification]
impl VerifyEmailNotification {
    fn mail(&self, user: &User) -> Message {
        let lines = Translations::of(user.preferred_locale());
        let message = Message::new().subject(lines.get("Verify Your Email - Whisper Money"));

        views::verify_email(&lines, &user.name, &self.url).into_message(message, &lines)
    }
}

impl PortOf for VerifyEmailNotification {
    const STORED_CLASS: &'static str = "App\\Notifications\\VerifyEmailNotification";
}

/// The `{hash}` of a verification link: `sha1($user->getEmailForVerification())`, in hex.
pub fn email_hash(email: &str) -> String {
    hex::encode(Sha1::digest(email.as_bytes()))
}

/// The `notifiable_type` of a reader's rows: the morph class of `App\Models\User`.
pub const NOTIFIABLE_USER: &str = "App\\Models\\User";

/// A reader's rows of the bell, as `$user->notifications()` reads them.
pub fn rows_of(user_id: Uuid) -> db::Builder {
    db::table("notifications")
        .filter(db::col("notifiable_type").eq(NOTIFIABLE_USER) & db::col("notifiable_id").eq(user_id))
}

/// Laravel's `database` channel: a row of `notifications` for the bell, its `data` the
/// notification's `toDatabase()`.
#[derive(Clone, Copy)]
pub struct Database;

/// A row of the bell: the PHP class it ports, and what `toDatabase()` returns. The address isn't
/// stored: it is how the PHP suite's notification fake recognizes the notifiable when it runs
/// against this app, which only knows a notifiable by its address.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DatabaseMessage {
    pub r#type: String,
    pub data: Value,
    pub notifiable_email: String,
}

impl DatabaseMessage {
    fn of<N: PortOf>(user: &User, data: Value) -> Self {
        Self {
            r#type: N::STORED_CLASS.to_owned(),
            data,
            notifiable_email: user.email.clone(),
        }
    }
}

#[notification::channel(name = "database")]
impl Database {
    async fn send(notifiable_id: Uuid, message: DatabaseMessage) -> laravel::Result<()> {
        let now = now_seconds()?;

        db::table("notifications")
            .insert(db::values! {
                id: laravel::str::uuid().to_string(),
                type: message.r#type,
                notifiable_type: NOTIFIABLE_USER,
                notifiable_id: notifiable_id.to_string(),
                data: serde_json::to_string(&message.data)?,
                read_at: None::<Timestamp>,
                created_at: now,
                updated_at: now,
            })
            .await?;

        Ok(())
    }
}

impl Receives<Database> for User {
    fn route(&self) -> Option<Uuid> {
        Some(self.id)
    }
}

/// One medal, one row in the bell: the medal's id and the figure that earned it
/// (`App\Notifications\AchievementUnlocked`).
#[derive(Clone, Debug, Serialize)]
pub struct AchievementUnlocked {
    pub achievement: Achievement,
}

// @parity notification:App\Notifications\AchievementUnlocked
#[notification]
impl AchievementUnlocked {
    #[via(Database)]
    fn database(&self, user: &User) -> DatabaseMessage {
        let achievement = &self.achievement;

        DatabaseMessage::of::<Self>(
            user,
            json!({
                "achievement_id": achievement.id,
                "key": achievement.key,
                "achieved_on": achievement.achieved_on.to_string(),
                "value": achievement.value,
                "percent": achievement.percent.as_ref().and_then(Decimal::to_f64).map(json_float),
                "currency_code": achievement.currency_code,
            }),
        )
    }
}

impl PortOf for AchievementUnlocked {
    const STORED_CLASS: &'static str = "App\\Notifications\\AchievementUnlocked";
}

/// The one row a reader gets when the first sweep backfills their medals, saying how many
/// (`App\Notifications\AchievementsWelcome`).
#[derive(Clone, Debug, Serialize)]
pub struct AchievementsWelcome {
    pub count: usize,
}

// @parity notification:App\Notifications\AchievementsWelcome
#[notification]
impl AchievementsWelcome {
    #[via(Database)]
    fn database(&self, user: &User) -> DatabaseMessage {
        DatabaseMessage::of::<Self>(user, json!({ "count": self.count }))
    }
}

impl PortOf for AchievementsWelcome {
    const STORED_CLASS: &'static str = "App\\Notifications\\AchievementsWelcome";
}

/// Rings the bell for a report that has just gone out (`App\Notifications\MonthlySummaryReady`).
/// Database only: the report itself travels by email. The headline is written in the reader's
/// language at send time, like the email it announces.
#[derive(Clone, Debug, Serialize)]
pub struct MonthlySummaryReady {
    pub summary: MonthlySummary,
}

// @parity notification:App\Notifications\MonthlySummaryReady
#[notification]
impl MonthlySummaryReady {
    #[via(Database)]
    fn database(&self, user: &User) -> DatabaseMessage {
        let summary = &self.summary;
        let money_locale = user.formatting_locale();

        DatabaseMessage::of::<Self>(
            user,
            json!({
                "summary_id": summary.id,
                "space_id": summary.space_id,
                "period": summary.period,
                "headline": Report::new(summary, user.preferred_locale(), &money_locale).headline(),
            }),
        )
    }
}

/// A new month where one of the user's accounts could run short, in the bell: the month, the
/// signature of the alerts it was rung for (so a retry does not ring twice) and their ids (so
/// starting a space's forecast over takes the row away). It keeps no amount and no account
/// (`App\Notifications\ForecastAlertRaised`).
#[derive(Clone, Debug, Serialize)]
pub struct ForecastAlertRaised {
    /// `Y-m`, the earliest month short.
    pub month: String,
    pub signature: String,
    pub alerts: Vec<Uuid>,
}

// @parity notification:App\Notifications\ForecastAlertRaised
#[notification]
impl ForecastAlertRaised {
    #[via(Database)]
    fn database(&self, user: &User) -> DatabaseMessage {
        DatabaseMessage::of::<Self>(
            user,
            json!({ "month": self.month, "signature": self.signature, "alerts": self.alerts }),
        )
    }
}

impl MonthlySummaryReady {
    /// Whether `user`'s bell already rang for `summary`: the row itself is the record, since
    /// `sent_at` is written after it.
    ///
    /// # Errors
    ///
    /// Fails when the notifications can't be read.
    pub async fn rang_for(user: &User, summary: &MonthlySummary) -> laravel::Result<bool> {
        Self::rows_about(user.id, summary).exists().await
    }

    /// The rows of `user_id`'s bell that announced `summary`.
    pub fn rows_about(user_id: Uuid, summary: &MonthlySummary) -> db::Builder {
        let summary_id = summary.id.to_string();

        rows_of(user_id).filter(
            db::col("type").eq(<Self as PortOf>::STORED_CLASS)
                & db::raw!("json_unquote(json_extract(data, '$.\"summary_id\"')) = {summary_id}"),
        )
    }
}

impl PortOf for MonthlySummaryReady {
    const STORED_CLASS: &'static str = "App\\Notifications\\MonthlySummaryReady";
}

impl PortOf for ForecastAlertRaised {
    const STORED_CLASS: &'static str = "App\\Notifications\\ForecastAlertRaised";
}

/// Rings the bell when a month of a monthly savings goal closes: met by how much, or missed by how
/// much. Database only, the figures as they stood at close: the goal's page has the live ones
/// (`App\Notifications\MonthlySavingsGoalClosed`).
#[derive(Clone, Debug, Serialize)]
pub struct MonthlySavingsGoalClosed {
    pub goal_id: Uuid,
    pub goal_name: String,
    /// The closed month's row of the goal's stats.
    pub month: MonthEntry,
    pub streak: usize,
}

impl MonthlySavingsGoalClosed {
    #[must_use]
    pub fn new(goal: &SavingsGoal, month: MonthEntry, streak: usize) -> Self {
        Self {
            goal_id: goal.id,
            goal_name: goal.name.clone(),
            month,
            streak,
        }
    }
}

// @parity notification:App\Notifications\MonthlySavingsGoalClosed
#[notification]
impl MonthlySavingsGoalClosed {
    #[via(Database)]
    fn database(&self, user: &User) -> DatabaseMessage {
        let month = &self.month;

        DatabaseMessage::of::<Self>(
            user,
            json!({
                "savings_goal_id": self.goal_id,
                "goal_name": self.goal_name,
                "month": month.month,
                "saved": month.saved,
                "target": month.target,
                "difference": month.difference,
                "met": month.status == SavingsGoalMonthStatus::Met,
                "streak": self.streak,
                "currency_code": user.currency_code,
            }),
        )
    }
}

impl PortOf for MonthlySavingsGoalClosed {
    const STORED_CLASS: &'static str = "App\\Notifications\\MonthlySavingsGoalClosed";
}

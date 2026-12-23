//! The mailables the PHP app sends (`app/Mail`), each with the PHP class it ports, and what every
//! mail shares: the markdown layout ([`markdown`]), the transports and the checks made before a
//! send ([`transport`]) and the unsubscribe half of a marketing mail
//! ([`MarketingUnsubscribe`]).

pub mod bank_health;
pub mod bank_notices;
pub mod banking;
pub mod drip;
pub mod inline_css;
pub mod markdown;
mod newsletter;
mod recipient_names;
pub mod transport;
pub mod updates;
pub mod views;

pub use newsletter::NewsletterMail;

use laravel::mail::{Mailable, Message};
use laravel::str::Uuid;
use laravel::time::civil::Date;
use laravel::time::{Timestamp, ToSpan, ZonedDateTime};
use serde::{Deserialize, Serialize};

use self::markdown::MarkdownMail;
use self::views::{BudgetNotice, ForecastAlertNotice, NoticeLimit, NoticeTransaction, SavingsGoalReminder};
use crate::enums::BudgetNotificationType;
use crate::http::handlers::email_unsubscribe;
use crate::http::handlers::onboarding::import_link;
use crate::locale::Translations;
use crate::models::{Account, Budget, BudgetPeriod, Transaction, User};
use crate::parity::PortOf;
use crate::services::forecast::calendar;
use crate::support::{dates, money};

/// The link someone on a phone asked for, to finish importing their history from a computer:
/// `App\Mail\OnboardingImportLinkEmail`. Signed when it is built, and good for
/// [`Self::LINK_LIFETIME_DAYS`]; it names the account, never the user.
///
/// Queued on [`crate::queue::EMAILS`] through the framework's delivery job, which retries three
/// times (10 seconds, then a minute apart) where PHP's `SendQueuedMailable` takes the mailable's
/// `$tries = 5` and `$backoff = [2, 5, 10, 30]`; the `emails` rate limit is applied by the mailer
/// itself ([`transport::Guarded`]).
// @parity mailable:App\Mail\OnboardingImportLinkEmail
#[derive(Clone, Debug, Serialize)]
pub struct OnboardingImportLinkEmail {
    pub user: User,
    pub account: Account,
    #[serde(skip)]
    url: String,
}

impl OnboardingImportLinkEmail {
    /// How long the link keeps working.
    pub const LINK_LIFETIME_DAYS: i64 = 7;

    /// # Errors
    ///
    /// Fails when the link can't be signed (no `APP_KEY`).
    pub fn new(user: User, account: Account) -> laravel::Result<Self> {
        let url = laravel::url::temporary_signed_route(
            import_link::show,
            Self::LINK_LIFETIME_DAYS.days(),
            [("account", account.id.to_string())],
        )?;

        Ok(Self { user, account, url })
    }

    /// The signed link back to the import.
    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }
}

impl Mailable for OnboardingImportLinkEmail {
    fn build(&self) -> laravel::Result<Message> {
        let lines = Translations::of(self.user.preferred_locale());
        let message = Message::new().subject(lines.get("Import your history from your computer"));

        Ok(
            views::onboarding_import_link(&lines, &self.user.name, &self.url, Self::LINK_LIFETIME_DAYS)
                .into_message(message, &lines),
        )
    }
}

impl PortOf for OnboardingImportLinkEmail {
    const PHP_CLASS: &'static str = "App\\Mail\\OnboardingImportLinkEmail";
}

/// A budget's news about the period in progress: a new transaction in it, or its spending close to
/// or over the limit: `App\Mail\BudgetNotificationEmail`, sent by
/// [`crate::services::budget_notifications`].
///
/// PHP's `SerializesModels` re-reads the user, budget, period and transaction, and the period's
/// spending, when the queued mail is rendered; here they are all taken when the mail is queued, a
/// moment after the assignment that triggered it, so the email describes the state that raised
/// it (a rename or a refund landing in between doesn't show). Queued on `emails` with the framework's retries, as
/// [`OnboardingImportLinkEmail`] is.
// @parity mailable:App\Mail\BudgetNotificationEmail
#[derive(Clone, Debug, Serialize)]
pub struct BudgetNotificationEmail {
    pub user: User,
    pub budget: Budget,
    pub period: BudgetPeriod,
    pub r#type: BudgetNotificationType,
    pub transaction: Option<Transaction>,
    /// What the period had spent when the mail was queued.
    pub spent: i64,
}

impl Mailable for BudgetNotificationEmail {
    fn build(&self) -> laravel::Result<Message> {
        let language = self.user.preferred_locale();
        let lines = Translations::of(language);
        let currency = if self.user.currency_code.is_empty() {
            "USD"
        } else {
            self.user.currency_code.as_str()
        };
        let allocated = self.period.allocated_amount;
        let budget_url = laravel::url::to(&format!("/budgets/{}", self.budget.id));
        let settings_url = laravel::url::to("/settings/notifications");
        let notice = BudgetNotice {
            kind: self.r#type,
            user_name: &self.user.name,
            budget_name: &self.budget.name,
            budget_url: &budget_url,
            settings_url: &settings_url,
            transaction: self.transaction.as_ref().map(|transaction| {
                let share = transaction.owner_share_of(transaction.amount);
                NoticeTransaction {
                    description: &transaction.description,
                    amount: money::format(share.abs(), currency),
                }
            }),
            period: (self.period.start_date, self.period.end_date),
            spent: money::format(self.spent, currency),
            limit: (allocated > 0).then(|| NoticeLimit {
                allocated: money::format(allocated, currency),
                remaining: money::format((allocated - self.spent).abs(), currency),
                is_over: self.spent >= allocated,
            }),
        };
        let message = Message::new().subject(lines.get(self.r#type.title()).replace(":budget", &self.budget.name));

        Ok(views::budget_notification(&lines, language, &notice).into_message(message, &lines))
    }
}

impl PortOf for BudgetNotificationEmail {
    const PHP_CLASS: &'static str = "App\\Mail\\BudgetNotificationEmail";
}

/// Told once per new strong forecast alert: one of the user's accounts could drop below zero, or
/// below the minimum they want to keep, in a coming month. It names the month and how far off it
/// is, and nothing else: no amount and no account (`App\Mail\ForecastAlertEmail`).
///
/// PHP queues the mailable itself and calls its `failed()` when delivery gives up for good, which
/// has no counterpart on a queued Rust mailable: [`crate::jobs::SendForecastAlertEmail`] sends it
/// from the queue instead, and hands the alerts back when it gives up.
// @parity mailable:App\Mail\ForecastAlertEmail partial
// Missing: being queued as the mailable itself (`SendQueuedMailable`): it is queued as a job.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ForecastAlertEmail {
    /// The language the user reads the app in.
    pub locale: String,
    /// `Y-m`, the earliest month short.
    pub month: String,
    /// Whole months from the user's month in progress to it.
    pub months_away: i64,
    /// The balance stays above zero but under the wanted minimum.
    pub below_minimum: bool,
    pub alert_ids: Vec<Uuid>,
}

impl ForecastAlertEmail {
    fn month_date(&self) -> Date {
        calendar::month_from_key(&self.month)
    }
}

impl Mailable for ForecastAlertEmail {
    fn build(&self) -> laravel::Result<Message> {
        let lines = Translations::of(&self.locale);
        let month = self.month_date();
        let month_with_year = lines.line_with(
            ":month :year",
            &[
                ("month", dates::month_name(month, &self.locale)),
                ("year", &month.year().to_string()),
            ],
        );
        let forecast_url = laravel::url::to("/forecast");
        let notifications_url = laravel::url::to("/settings/notifications");
        let notice = ForecastAlertNotice {
            month_with_year: &month_with_year,
            months_away: self.months_away,
            below_minimum: self.below_minimum,
            forecast_url: &forecast_url,
            notifications_url: &notifications_url,
        };
        let subject = lines.line_with(
            "One of your accounts could run short in :month",
            &[("month", dates::month_name(month, &self.locale))],
        );

        Ok(views::forecast_alert(&lines, &notice).into_message(Message::new().subject(subject), &lines))
    }
}

impl PortOf for ForecastAlertEmail {
    const PHP_CLASS: &'static str = "App\\Mail\\ForecastAlertEmail";
}

/// Sent once a month, a few days before it ends, listing every monthly savings goal still short of
/// its target, each with how far along it is and never an amount
/// (`App\Mail\MonthlySavingsGoalReminderEmail`).
///
/// PHP queues the mailable itself and, when delivery gives up for good, its `failed()` hands the
/// goals' periods back to the next run: [`crate::jobs::SendMonthlySavingsGoalReminderEmail`] sends
/// it from the queue instead, and does that when it gives up.
// @parity mailable:App\Mail\MonthlySavingsGoalReminderEmail partial
// Missing: being queued as the mailable itself (`SendQueuedMailable`): it is queued as a job.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MonthlySavingsGoalReminderEmail {
    /// The language the user reads the app in.
    pub locale: String,
    pub user_name: String,
    /// `Y-m`.
    pub month: String,
    /// Each goal behind, with how far along it is in whole percent.
    pub goals: Vec<(String, i64)>,
    pub days_left: i64,
    /// The periods claimed for it, handed back when it can't be delivered.
    pub period_ids: Vec<Uuid>,
}

impl Mailable for MonthlySavingsGoalReminderEmail {
    fn build(&self) -> laravel::Result<Message> {
        let lines = Translations::of(&self.locale);
        let month_name = dates::month_name(calendar::month_from_key(&self.month), &self.locale);
        let goals_url = laravel::url::to("/budgets");
        let settings_url = laravel::url::to("/settings/notifications");
        let reminder = SavingsGoalReminder {
            user_name: &self.user_name,
            month_name,
            days_left: self.days_left,
            goals: &self.goals,
            goals_url: &goals_url,
            settings_url: &settings_url,
        };
        let subject = lines.choice(
            "{1}1 day left to reach this month's savings targets|[2,*]:days days left to reach this month's savings targets",
            self.days_left,
            &[("days", &self.days_left.to_string())],
        );

        Ok(views::monthly_savings_goal_reminder(&lines, &reminder)
            .into_message(Message::new().subject(subject), &lines))
    }
}

impl PortOf for MonthlySavingsGoalReminderEmail {
    const PHP_CLASS: &'static str = "App\\Mail\\MonthlySavingsGoalReminderEmail";
}

/// The monthly export of every active reader's address, the CSV attached, for the owners
/// (`App\Mail\UserEmailsReportEmail`). In English: it is ours, not a reader's.
// @parity mailable:App\Mail\UserEmailsReportEmail
#[derive(Clone, Debug, Serialize)]
pub struct UserEmailsReportEmail {
    pub csv: String,
    #[serde(rename = "userCount")]
    pub user_count: usize,
    #[serde(rename = "fileName")]
    pub file_name: String,
}

impl Mailable for UserEmailsReportEmail {
    fn build(&self) -> laravel::Result<Message> {
        let lines = Translations::of("en");
        let message = Message::new()
            .subject(format!("Monthly user emails export: {} users", self.user_count))
            .attach(
                laravel::mail::Attachment::from_bytes(self.csv.clone().into_bytes(), self.file_name.clone())
                    .content_type("text/csv"),
            );

        Ok(views::user_emails_report(self.user_count).into_message(message, &lines))
    }
}

impl PortOf for UserEmailsReportEmail {
    const PHP_CLASS: &'static str = "App\\Mail\\UserEmailsReportEmail";
}

/// `App\Mail\Concerns\MarketingUnsubscribe`: the signed link a marketing mail's footer points at,
/// and the RFC 8058 headers that let a mailbox offer the same thing without opening the message.
/// The link names the preference by its route, so it can never be edited into switching off
/// something else.
#[derive(Clone, Debug)]
pub struct MarketingUnsubscribe {
    url: String,
}

impl MarketingUnsubscribe {
    /// The link for `user`. A newsletter also names the copy it came in (`recipient`), which the
    /// signature covers.
    ///
    /// # Errors
    ///
    /// Fails when the link can't be signed (no `APP_KEY`).
    pub fn for_user(user: Uuid, recipient: Option<Uuid>) -> laravel::Result<Self> {
        let mut parameters = vec![("user", user.to_string())];
        parameters.extend(recipient.map(|recipient| ("recipient", recipient.to_string())));

        Ok(Self {
            url: laravel::url::signed_route(email_unsubscribe::marketing, parameters)?,
        })
    }

    /// The footer's placeholder link, `#`, for a newsletter shown to nobody in particular (the
    /// admin's preview, a test send to a bare address).
    #[must_use]
    pub fn placeholder() -> Self {
        Self { url: "#".to_owned() }
    }

    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }

    /// `List-Unsubscribe` and `List-Unsubscribe-Post`, which Gmail and Apple Mail read to draw
    /// their own "Unsubscribe" button.
    pub fn headers(&self, message: Message) -> Message {
        one_click_unsubscribe(message, &self.url)
    }

    /// The footer line, `mail.partials.marketing-unsubscribe`, in the message's subcopy slot.
    #[must_use]
    pub fn footer(&self, body: MarkdownMail, lines: &Translations) -> MarkdownMail {
        let label = lines.get("Stop receiving news and offers");
        let link = format!(
            "<a href=\"{}\">{}</a>",
            markdown::escape(&self.url),
            markdown::escape(&label)
        );

        body.subcopy_slot(&link, &label)
    }
}

/// The RFC 8058 headers that let a mailbox offer its own unsubscribe button, pointing at `url`.
pub fn one_click_unsubscribe(message: Message, url: &str) -> Message {
    message
        .header("List-Unsubscribe", format!("<{url}>"))
        .header("List-Unsubscribe-Post", "List-Unsubscribe=One-Click")
}

/// `App\Mail\Concerns\LocalisesTrialEnd`: the trial's end on the reader's calendar. Stripe reports
/// it in UTC, which can be the day before or after for the reader; a timezone that doesn't parse
/// (legacy rows) falls back to the app's, UTC.
#[must_use]
pub fn local_trial_end(trial_ends_at: Timestamp, user: &User) -> ZonedDateTime {
    trial_ends_at.to_zoned_datetime(user.local_timezone())
}

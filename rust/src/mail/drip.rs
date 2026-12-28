//! The drip emails (`App\Mail\Drip`): what `DripMail` gives each of them (the sender, the UTM
//! parameters on every link), the onboarding campaign, the paywall follow-up, the AI consent
//! follow-up, the monthly summary's two, the inactive readers' two, the bank consent warning,
//! the day's medals, the two about a payment that failed, and those about a trial, a renewal, a
//! pause or a subscription that ends.
//!
//! PHP queues a drip mail on `emails` with `$tries = 5` and a `RateLimited('emails')` middleware;
//! here the framework's delivery job sends it, as [`super::OnboardingImportLinkEmail`] describes,
//! and the rate limit is the mailer's own ([`super::transport::Guarded`]).

use laravel::mail::{Attachment, Mailable, Message};
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use laravel::view::view;
use serde::Serialize;
use serde_json::{Value, json};

use super::markdown::{self, ButtonColor, MarkdownMail};
use super::views::{self, WhileAway};
use super::{MarketingUnsubscribe, one_click_unsubscribe};
use crate::actions::subscriptions::TRIAL_EXTENSION_DAYS;
use crate::config::ai_monthly_summary::AiMonthlySummary;
use crate::config::mail::DripFrom;
use crate::enums::{BankingProvider, CardFormat, CardTheme, DunningStep};
use crate::http::handlers::email_unsubscribe;
use crate::locale::Translations;
use crate::models::{
    Achievement, BankingConnection, ConnectionHealth, FailedInvoice, MonthlySummary, Transaction, User,
};
use crate::parity::PortOf;
use crate::services::achievements::card::{self, Card};
use crate::services::achievements::{catalog, progress};
use crate::services::cancellation_offers::extendable_canceled_trial;
use crate::services::monthly_summary::email::{Presented, Tile, Tone, present};
use crate::services::upcoming_charge::Charge;
use crate::services::while_away_recap::Recap;
use crate::services::{trial_progress, year_in_review};
use crate::support::dates::{add_months_overflowing, app_date, long_date, month_name, utc};
use crate::support::{figures, money};

/// A drip email's envelope: from the two of us, under `subject` (`DripMail::envelope()`).
fn message(subject: String) -> Message {
    Message::new().from(DripFrom::address()).subject(subject)
}

/// `config('app.url') . $path`, as the onboarding campaign's views build their buttons: no UTM.
fn app_link(path: &str) -> String {
    format!("{}{path}", laravel::config().app.url)
}

/// A marketing drip's message: `body` with the unsubscribe footer, under `subject`, carrying the
/// one-click unsubscribe headers. Replies go back to us when the email asks the reader to write.
fn marketing_message(
    unsubscribe: &MarketingUnsubscribe,
    lines: &Translations,
    subject: String,
    body: MarkdownMail,
    replies_to_sender: bool,
) -> Message {
    let mut envelope = message(subject);
    if replies_to_sender {
        envelope = envelope.reply_to(vec![DripFrom::address()]);
    }

    unsubscribe
        .footer(body, lines)
        .into_message(unsubscribe.headers(envelope), lines)
}

/// A marketing drip email that needs nothing but its reader: the struct, `new()` signing its
/// unsubscribe link, and the PHP class it ports.
macro_rules! marketing_drip_email {
    ($(#[$attribute:meta])* $name:ident => $stored_class:literal) => {
        $(#[$attribute])*
        #[derive(Clone, Debug, Serialize)]
        pub struct $name {
            pub user: User,
            #[serde(skip)]
            unsubscribe: MarketingUnsubscribe,
        }

        impl $name {
            /// # Errors
            ///
            /// Fails when the unsubscribe link can't be signed (no `APP_KEY`).
            pub fn new(user: User) -> laravel::Result<Self> {
                let unsubscribe = MarketingUnsubscribe::for_user(user.id, None)?;

                Ok(Self { user, unsubscribe })
            }
        }

        impl PortOf for $name {
            const STORED_CLASS: &'static str = $stored_class;
        }
    };
}

// @parity mailable:App\Mail\Drip\WelcomeEmail
marketing_drip_email! {
    /// Half an hour after signing up, who we are and what the app does (`App\Mail\Drip\WelcomeEmail`).
    WelcomeEmail => "App\\Mail\\Drip\\WelcomeEmail"
}

impl Mailable for WelcomeEmail {
    fn build(&self) -> laravel::Result<Message> {
        let lines = Translations::of(self.user.preferred_locale());
        let subject = lines.get("Welcome to Whisper Money - Your Privacy-First Finance App");

        Ok(marketing_message(
            &self.unsubscribe,
            &lines,
            subject,
            views::drip_welcome(&lines, &self.user.name),
            false,
        ))
    }
}

// @parity mailable:App\Mail\Drip\OnboardingReminderEmail
marketing_drip_email! {
    /// A day after signing up, to a reader who hasn't finished onboarding
    /// (`App\Mail\Drip\OnboardingReminderEmail`).
    OnboardingReminderEmail => "App\\Mail\\Drip\\OnboardingReminderEmail"
}

impl Mailable for OnboardingReminderEmail {
    fn build(&self) -> laravel::Result<Message> {
        let lines = Translations::of(self.user.preferred_locale());
        let body = views::drip_onboarding_reminder(&lines, &self.user.name, &app_link("/onboarding"));

        Ok(marketing_message(
            &self.unsubscribe,
            &lines,
            lines.get("Need Help Getting Started?"),
            body,
            false,
        ))
    }
}

// @parity mailable:App\Mail\Drip\ImportHelpEmail
marketing_drip_email! {
    /// A day after signing up, to an onboarded reader with nothing imported yet
    /// (`App\Mail\Drip\ImportHelpEmail`).
    ImportHelpEmail => "App\\Mail\\Drip\\ImportHelpEmail"
}

impl Mailable for ImportHelpEmail {
    fn build(&self) -> laravel::Result<Message> {
        let lines = Translations::of(self.user.preferred_locale());
        let body = views::drip_import_help(&lines, &self.user.name, &app_link("/dashboard"));

        Ok(marketing_message(
            &self.unsubscribe,
            &lines,
            lines.get("Let's Import Your Transactions"),
            body,
            false,
        ))
    }
}

// @parity mailable:App\Mail\Drip\FeedbackEmail
marketing_drip_email! {
    /// Five days after signing up, asking how it is going (`App\Mail\Drip\FeedbackEmail`).
    FeedbackEmail => "App\\Mail\\Drip\\FeedbackEmail"
}

impl Mailable for FeedbackEmail {
    fn build(&self) -> laravel::Result<Message> {
        let lines = Translations::of(self.user.preferred_locale());
        let body = views::drip_feedback(&lines, &self.user.name);

        Ok(marketing_message(
            &self.unsubscribe,
            &lines,
            lines.get("How's Your Experience So Far?"),
            body,
            false,
        ))
    }
}

// @parity mailable:App\Mail\Drip\PromoCodeEmail
marketing_drip_email! {
    /// The founder discount, to a free reader with real movements in (`App\Mail\Drip\PromoCodeEmail`).
    PromoCodeEmail => "App\\Mail\\Drip\\PromoCodeEmail"
}

impl PromoCodeEmail {
    /// The code the email gives away.
    pub const PROMO_CODE: &'static str = "FOUNDER";
}

impl Mailable for PromoCodeEmail {
    fn build(&self) -> laravel::Result<Message> {
        let lines = Translations::of(self.user.preferred_locale());
        let body = views::drip_promo_code(&lines, &self.user.name, Self::PROMO_CODE, &app_link("/subscribe"));
        let subject = lines.get("Your Founder Discount - 80% Off First Period");

        Ok(marketing_message(&self.unsubscribe, &lines, subject, body, false))
    }
}

// @parity mailable:App\Mail\Drip\PaywallFollowUpEmail
marketing_drip_email! {
    /// The day after onboarding, to a reader who saw the plans and stayed free, asking why
    /// (`App\Mail\Drip\PaywallFollowUpEmail`). Replies come to us.
    PaywallFollowUpEmail => "App\\Mail\\Drip\\PaywallFollowUpEmail"
}

impl Mailable for PaywallFollowUpEmail {
    fn build(&self) -> laravel::Result<Message> {
        let lines = Translations::of(self.user.preferred_locale());
        let body = views::drip_paywall_follow_up(&lines, &self.user.name);
        let subject = lines.get("What stopped you from getting started?");

        Ok(marketing_message(&self.unsubscribe, &lines, subject, body, true))
    }
}

/// `DripMail::utmParameters()`: where a click on one of the campaign's links came from.
fn utm_parameters(campaign: &str) -> String {
    format!("utm_source=drip&utm_medium=email&utm_campaign={campaign}")
}

/// `$url` with `DripMail::utmParameters()` and a `utm_content` naming the link, so the landing page
/// is put down to this email.
fn with_utm(url: &str, campaign: &str, content: &str) -> String {
    let glue = if url.contains('?') { '&' } else { '?' };

    format!("{url}{glue}{}&utm_content={content}", utm_parameters(campaign))
}

/// The permanent signed link that switches the summary off: the reader may act on it months after
/// the send, and an expired unsubscribe link is worse than none.
fn unsubscribe_url(user: &User) -> laravel::Result<String> {
    laravel::url::signed_route(email_unsubscribe::monthly_summary, [("user", user.id.to_string())])
}

/// The monthly summary email: a short note in percentages that points into the report screen,
/// where every amount lives (`App\Mail\Drip\MonthlySummaryEmail`). A designed view rather than a
/// markdown mail, so HTML only, as PHP sends it.
///
/// Everything it says is worked out when it is made, since the reader's medals and plan take a
/// query; PHP works them out when the queued mail renders, a moment later.
// @parity mailable:App\Mail\Drip\MonthlySummaryEmail
#[derive(Clone, Debug, Serialize)]
pub struct MonthlySummaryEmail {
    pub user: User,
    pub summary: MonthlySummary,
    /// The analysis, or `None` when the reader isn't entitled to one or the model failed. Never
    /// printed: it quotes amounts, so the email only says whether it waits in the report.
    pub analysis: Option<String>,
    /// The rendered card, or `None` when drawing it failed: the report goes out either way.
    pub card_url: Option<String>,
    pub pro: bool,
    pub space_name: Option<String>,
    #[serde(skip)]
    subject: String,
    #[serde(skip)]
    unsubscribe_url: String,
    #[serde(skip)]
    view: Value,
}

impl MonthlySummaryEmail {
    const CAMPAIGN: &str = "monthly-summary";

    /// The email for `summary`, written in the reader's language.
    ///
    /// # Errors
    ///
    /// Fails when the reader's medals or plan can't be read, or a link can't be signed.
    pub async fn new(
        user: User,
        summary: MonthlySummary,
        analysis: Option<String>,
        card_url: Option<String>,
        pro: bool,
        space_name: Option<String>,
    ) -> laravel::Result<Self> {
        let language = user.preferred_locale().to_owned();
        let lines = Translations::of(&language);
        let presented = present(&user, &summary, &language, pro).await?;
        let month = ("month", presented.month_name);
        let report_url = laravel::url::to(&format!("/summaries/{}", summary.id));
        let has_pro_plan = user.has_pro_plan().await?;
        let (locked_action, locked_url) = if has_pro_plan {
            ("Turn AI on in Settings", "/settings/notifications")
        } else {
            ("See Standard", "/subscribe")
        };
        let unsubscribe_url = unsubscribe_url(&user)?;
        let link = |content: &str| with_utm(&report_url, Self::CAMPAIGN, content);
        let analysis_enabled = AiMonthlySummary::enabled().await?;

        let view = json!({
            "subject": presented.subject,
            "preheader": lines.line_with("…and your :month card, ready to share.", &[month]),
            "app_url": laravel::config().app.url.trim_end_matches('/'),
            "space_line": space_name.as_ref().map(|name| lines.line_with("Space: :name", &[("name", name)])),
            "headline": presented.headline,
            "lede": presented.lede,
            "complete": summary.complete,
            "incomplete_notice": presented.incomplete_notice,
            "kpis": tiles(&presented),
            "kpi_share": 100 / presented.kpis.len().max(1),
            // Switched off, the section goes unless an analysis was already written: no Pro pitch
            // for a feature nobody gets, no apology for one never attempted.
            "analysis_shown": analysis_enabled || analysis.is_some(),
            "analysis_written": analysis.is_some(),
            "analysis_teaser": presented.analysis_teaser,
            "pro": pro,
            "locked_pitch": lines.get("That figure did not come out of nowhere, and Standard tells you where from: what moved it, what is going to repeat next month, and which budget is about to fall short."),
            "locked_action": lines.get(locked_action),
            "locked_url": with_utm(&laravel::url::to(locked_url), Self::CAMPAIGN, "locked-analysis"),
            "report_url": link("report"),
            "analysis_url": format!("{}#analysis", link("analysis")),
            "inside": presented.inside,
            "card_url": card_url,
            "card_alt": lines.line_with("Your :month card", &[month]),
            "share_url": format!("{}#share", link("share")),
            "share_blurb": lines.line_with("Your :month in one image: percentages and streaks, not a single amount.", &[month]),
            "history_url": with_utm(&laravel::url::to("/summaries"), Self::CAMPAIGN, "history"),
            "preferences_url": with_utm(&laravel::url::to("/settings/notifications"), Self::CAMPAIGN, "preferences"),
            "unsubscribe_url": unsubscribe_url,
            "t": {
                "month_summary": lines.line_with(":month summary", &[month]),
                "why": lines.get("Why this happened"),
                "read_analysis": lines.get("Read my analysis"),
                "written_by_model": lines.get("Written by a model from your month's totals and the names of your accounts, never from your individual transactions. You can turn it off in Settings → AI."),
                "could_not_write": lines.get("We could not write your analysis this month. Every figure in the report is unaffected."),
                "see_report": lines.get("See the full report"),
                "get_card": lines.get("Get the card"),
                "why_you_get_this": lines.get("You get this email because your monthly summary is on."),
                "preferences": lines.get("Email preferences"),
                "turn_off": lines.get("Turn the summary off"),
                "open_in_app": lines.get("Open in the app"),
                "privacy": lines.get("Whisper Money · Your data is never sold or shared with advertisers."),
            },
        });

        Ok(Self {
            user,
            summary,
            analysis,
            card_url,
            pro,
            space_name,
            subject: presented.subject,
            unsubscribe_url,
            view,
        })
    }
}

/// The strip's tiles with their colour worked out.
fn tiles(presented: &Presented) -> Vec<Value> {
    presented
        .kpis
        .iter()
        .map(
            |Tile {
                 value,
                 label,
                 sub,
                 tone,
             }| { json!({ "value": value, "label": label, "sub": sub, "colour": Tone::colour(*tone) }) },
        )
        .collect()
}

impl Mailable for MonthlySummaryEmail {
    fn build(&self) -> laravel::Result<Message> {
        let html = view("rust::mail.monthly-summary", &self.view).render()?;

        Ok(one_click_unsubscribe(message(self.subject.clone()), &self.unsubscribe_url).html(html.into_string()))
    }
}

impl PortOf for MonthlySummaryEmail {
    const STORED_CLASS: &'static str = "App\\Mail\\Drip\\MonthlySummaryEmail";
}

/// The nudge on the first day of the window when a month isn't ready to report
/// (`App\Mail\Drip\MonthlySummaryReminderEmail`). It never claims the reader will miss out: the
/// report goes out on the deadline either way.
// @parity mailable:App\Mail\Drip\MonthlySummaryReminderEmail
#[derive(Clone, Debug, Serialize)]
pub struct MonthlySummaryReminderEmail {
    pub user: User,
    /// The month's first day.
    pub month: Date,
    pub deadline: Date,
    #[serde(skip)]
    unsubscribe_url: String,
}

impl MonthlySummaryReminderEmail {
    /// # Errors
    ///
    /// Fails when the unsubscribe link can't be signed (no `APP_KEY`).
    pub fn new(user: User, month: Date, deadline: Date) -> laravel::Result<Self> {
        let unsubscribe_url = unsubscribe_url(&user)?;

        Ok(Self {
            user,
            month,
            deadline,
            unsubscribe_url,
        })
    }
}

impl Mailable for MonthlySummaryReminderEmail {
    fn build(&self) -> laravel::Result<Message> {
        let language = self.user.preferred_locale();
        let lines = Translations::of(language);
        let month = ("month", month_name(self.month, language));
        // PHP's public `$deadline` (a Carbon) is merged into the view after `contentData()` and
        // overrides the formatted date, so the body prints it as a Carbon string: a PHP bug, kept.
        let deadline = format!("{} 00:00:00", self.deadline);
        let label = lines.get("Turn the monthly summary off");
        let link = format!(
            "<a href=\"{}\">{}</a>",
            markdown::escape(&self.unsubscribe_url),
            markdown::escape(&label)
        );

        let body = MarkdownMail::new()
            .heading(&lines.line_with("Your :month summary is waiting on you", &[month]))
            .line(&lines.line_with("Hi :name,", &[("name", &self.user.name)]))
            .line(&lines.line_with(
                "We are putting your :month summary together and part of it is missing: nothing new has reached your accounts since the month closed, so what we would send you now would be short.",
                &[month],
            ))
            .line(&format!(
                "**{}** {}",
                lines.line_with("It goes out on :date whatever happens.", &[("date", &deadline)]),
                lines.get("Sync your banks or import your transactions before then and it goes out complete instead, with the categories, the budgets and the comparison against the month before."),
            ))
            .button(&lines.get("Update my data"), &laravel::url::to("/dashboard"), ButtonColor::Primary)
            .line(&lines.line_with(
                "And if you are done with :month and there is nothing left to add, ignore this: the summary will arrive on its own.",
                &[month],
            ))
            .line("Víctor")
            .subcopy_slot(&link, &label);
        let subject = lines.line_with("Your :month summary is waiting on your data", &[month]);

        Ok(body.into_message(one_click_unsubscribe(message(subject), &self.unsubscribe_url), &lines))
    }
}

impl PortOf for MonthlySummaryReminderEmail {
    const STORED_CLASS: &'static str = "App\\Mail\\Drip\\MonthlySummaryReminderEmail";
}

/// Two days after a deliberate opt-in, what the AI has been doing since
/// (`App\Mail\Drip\AiConsentFollowUpEmail`). Marketing: it carries the one-click unsubscribe.
// @parity mailable:App\Mail\Drip\AiConsentFollowUpEmail
#[derive(Clone, Debug, Serialize)]
pub struct AiConsentFollowUpEmail {
    pub user: User,
    #[serde(skip)]
    unsubscribe: MarketingUnsubscribe,
}

impl AiConsentFollowUpEmail {
    /// # Errors
    ///
    /// Fails when the unsubscribe link can't be signed (no `APP_KEY`).
    pub fn new(user: User) -> laravel::Result<Self> {
        let unsubscribe = MarketingUnsubscribe::for_user(user.id, None)?;

        Ok(Self { user, unsubscribe })
    }
}

impl Mailable for AiConsentFollowUpEmail {
    fn build(&self) -> laravel::Result<Message> {
        let lines = Translations::of(self.user.preferred_locale());
        let body = MarkdownMail::new()
            .heading(&lines.line_with("Your AI assistant is hard at work, :name", &[("name", &self.user.name)]))
            .line(&lines.get("A couple of days ago you turned on AI-powered insights in Whisper Money. We wanted to check in and show you what it has been doing for you behind the scenes."))
            .subheading(&lines.get("Your transactions, categorised automatically"))
            .line(&lines.get("Instead of sorting every transaction by hand, our AI suggests a category for each one — so your spending breakdown stays accurate and up to date with almost no effort from you."))
            .button(
                &lines.get("See your categorised transactions"),
                &laravel::url::to("/transactions?category_source=ai"),
                ButtonColor::Primary,
            )
            .subheading(&lines.get("Private by design, always"))
            .line(&lines.get("Turning on AI never changes who owns your data — you do. We only use it to help you understand your own finances, and you can revoke this consent at any time from your settings."))
            .line(&lines.get("If you have any questions, **just reply to this email**. We personally read every message."))
            .lines(&[
                lines.get("Best,"),
                lines.get("Víctor & Álvaro"),
                lines.get("Founders of Whisper Money"),
            ]);
        let body = self.unsubscribe.footer(body, &lines);
        let message = self
            .unsubscribe
            .headers(message(lines.get("Putting AI to work on your finances")));

        Ok(body.into_message(message, &lines))
    }
}

impl PortOf for AiConsentFollowUpEmail {
    const STORED_CLASS: &'static str = "App\\Mail\\Drip\\AiConsentFollowUpEmail";
}

/// A drip email's link into the app, tagged with the campaign and the link's own `utm_content`
/// (`route($name, $emailUtm + ['utm_content' => …])`).
fn campaign_link(path: &str, campaign: &str, content: &str) -> String {
    with_utm(&laravel::url::to(path), campaign, content)
}

/// A drip email that asks for a reply: from the two of us, and replies go back to us.
fn replying_message(subject: String) -> Message {
    message(subject).reply_to(vec![DripFrom::address()])
}

/// A week since the last visit, to an onboarded reader with no bank connected: their numbers are
/// going stale (`App\Mail\Drip\InactiveNoBankEmail`). It is a reminder the reader manages in the
/// notification settings, not marketing, so it carries no unsubscribe link.
// @parity mailable:App\Mail\Drip\InactiveNoBankEmail
#[derive(Clone, Debug, Serialize)]
pub struct InactiveNoBankEmail {
    pub user: User,
}

impl InactiveNoBankEmail {
    const CAMPAIGN: &'static str = "inactive-no-bank";
}

impl Mailable for InactiveNoBankEmail {
    fn build(&self) -> laravel::Result<Message> {
        let lines = Translations::of(self.user.preferred_locale());
        let link = |path: &str, content: &str| campaign_link(path, Self::CAMPAIGN, content);
        let body = views::drip_inactive_no_bank(
            &lines,
            &self.user.name,
            &link("/settings/connections", "connect-bank"),
            &link("/dashboard", "dashboard"),
            &link("/settings/notifications", "notification-settings"),
        );
        let subject = lines.get("Your accounts have not been updated in a week");

        Ok(body.into_message(replying_message(subject), &lines))
    }
}

impl PortOf for InactiveNoBankEmail {
    const STORED_CLASS: &'static str = "App\\Mail\\Drip\\InactiveNoBankEmail";
}

/// "While you were away": two weeks since the last visit, to a paying reader with a bank
/// connected (`App\Mail\Drip\InactiveBankedEmail`). Counts and a percentage, never an amount.
// @parity mailable:App\Mail\Drip\InactiveBankedEmail
#[derive(Clone, Debug, Serialize)]
pub struct InactiveBankedEmail {
    pub user: User,
    pub recap: Recap,
    #[serde(skip)]
    unsubscribe: MarketingUnsubscribe,
}

impl InactiveBankedEmail {
    const CAMPAIGN: &'static str = "inactive-banked";

    /// # Errors
    ///
    /// Fails when the unsubscribe link can't be signed (no `APP_KEY`).
    pub fn new(user: User, recap: Recap) -> laravel::Result<Self> {
        let unsubscribe = MarketingUnsubscribe::for_user(user.id, None)?;

        Ok(Self {
            user,
            recap,
            unsubscribe,
        })
    }

    fn count_line(lines: &Translations, key: &str, count: i64, locale: &str) -> String {
        lines.choice(key, count, &[("count", &figures::count(count, locale))])
    }

    fn while_away(&self, lines: &Translations, locale: &str) -> WhileAway {
        let uncategorized = if self.recap.uncategorized > 0 {
            Self::count_line(
                lines,
                "{1} **1** of them still needs a category.|[2,*] **:count** of them still need a category.",
                self.recap.uncategorized,
                locale,
            )
        } else {
            lines.get("All of them are already categorized.")
        };

        WhileAway {
            new_transactions: Self::count_line(
                lines,
                "{1} **1 new transaction** came in from your bank.|[2,*] **:count new transactions** came in from your bank.",
                self.recap.new_transactions,
                locale,
            ),
            uncategorized,
            spending: self.spending_line(lines, locale),
        }
    }

    fn spending_line(&self, lines: &Translations, locale: &str) -> Option<String> {
        let change = self.recap.spending_change?;
        if change.abs() < 1.0 {
            return Some(lines.get("So far this month you have spent about the same as by this point last month."));
        }

        let rate = figures::percent(change.abs(), locale, false, 0);
        let key = if change > 0.0 {
            "So far this month you have spent :rate more than by this point last month."
        } else {
            "So far this month you have spent :rate less than by this point last month."
        };

        Some(lines.line_with(key, &[("rate", &rate)]))
    }
}

impl Mailable for InactiveBankedEmail {
    fn build(&self) -> laravel::Result<Message> {
        let locale = self.user.preferred_locale();
        let lines = Translations::of(locale);
        let has_new_transactions = self.recap.new_transactions > 0;
        let subject = if has_new_transactions {
            Self::count_line(
                &lines,
                "{1} 1 new transaction came in while you were away|[2,*] :count new transactions came in while you were away",
                self.recap.new_transactions,
                locale,
            )
        } else {
            lines.get("Nothing has synced from your bank in two weeks")
        };
        let while_away = has_new_transactions.then(|| self.while_away(&lines, locale));
        let link = |path: &str, content: &str| campaign_link(path, Self::CAMPAIGN, content);
        let body = views::drip_inactive_banked(
            &lines,
            &self.user.name,
            while_away.as_ref(),
            &link("/transactions", "transactions"),
            &link("/settings/connections", "reconnect"),
        );

        Ok(marketing_message(&self.unsubscribe, &lines, subject, body, true))
    }
}

impl PortOf for InactiveBankedEmail {
    const STORED_CLASS: &'static str = "App\\Mail\\Drip\\InactiveBankedEmail";
}

/// The bank consent runs out within the week: renew it before syncing stops
/// (`App\Mail\Drip\ConnectionExpiringEmail`).
// @parity mailable:App\Mail\Drip\ConnectionExpiringEmail
#[derive(Clone, Debug, Serialize)]
pub struct ConnectionExpiringEmail {
    pub user: User,
    #[serde(rename = "bankingConnection")]
    pub banking_connection: BankingConnection,
}

impl Mailable for ConnectionExpiringEmail {
    fn build(&self) -> laravel::Result<Message> {
        let locale = self.user.preferred_locale();
        let lines = Translations::of(locale);
        let connection = &self.banking_connection;
        let provider = connection.aspsp_name.as_str();
        // `isoFormat('LL')` on the stored instant, in the app's timezone (UTC).
        let expires_on = connection
            .valid_until
            .map(|valid_until| long_date(app_date(valid_until), locale))
            .unwrap_or_default();
        // `route('open-banking.reconnect', [$connection, ...utmParameters()])`: no `utm_content`.
        let reconnect_url = format!(
            "{}?{}",
            laravel::url::to(&format!("/open-banking/connections/{}/reconnect", connection.id)),
            utm_parameters("connection-expiring")
        );
        let body = views::drip_connection_expiring(&lines, &self.user.name, provider, &expires_on, &reconnect_url);
        let subject = lines.line_with("Your :provider connection expires soon", &[("provider", provider)]);

        Ok(body.into_message(replying_message(subject), &lines))
    }
}

impl PortOf for ConnectionExpiringEmail {
    const STORED_CLASS: &'static str = "App\\Mail\\Drip\\ConnectionExpiringEmail";
}

/// Some of the reader's banks stopped syncing days ago and are still broken
/// (`App\Mail\Drip\BankReconnectEmail`).
// @parity mailable:App\Mail\Drip\BankReconnectEmail
#[derive(Clone, Debug, Serialize)]
pub struct BankReconnectEmail {
    pub user: User,
    /// The broken connections, at least one.
    #[serde(rename = "bankingConnections")]
    pub banking_connections: Vec<ConnectionHealth>,
    /// Whether a reminder about one of them already went out, so this one says they are still broken.
    #[serde(rename = "isFollowUp")]
    pub is_follow_up: bool,
}

impl BankReconnectEmail {
    fn subject(&self, lines: &Translations) -> String {
        if self.banking_connections.len() > 1 {
            return lines.get(if self.is_follow_up {
                "Your banks are still not syncing"
            } else {
                "Your banks have stopped syncing"
            });
        }
        let provider = self
            .banking_connections
            .first()
            .map_or("", |connection| connection.aspsp_name.as_str());

        lines.line_with(
            if self.is_follow_up {
                ":provider is still not syncing"
            } else {
                ":provider has stopped syncing"
            },
            &[("provider", provider)],
        )
    }
}

impl Mailable for BankReconnectEmail {
    fn build(&self) -> laravel::Result<Message> {
        let locale = self.user.preferred_locale();
        let lines = Translations::of(locale);
        let utm = utm_parameters("bank-reconnect");
        let banks: Vec<views::BankToReconnect<'_>> = self
            .banking_connections
            .iter()
            .map(|connection| {
                let at_the_bank = connection.provider == BankingProvider::EnableBanking;
                // Straight to the bank's consent screen, or to where the credentials are updated.
                let url = if at_the_bank {
                    BankingConnection::reconnect_url(connection.id)
                } else {
                    laravel::url::to("/settings/connections")
                };

                views::BankToReconnect {
                    provider: &connection.aspsp_name,
                    broken_on: connection
                        .broken_at
                        .map(|broken_at| long_date(app_date(broken_at), locale))
                        .unwrap_or_default(),
                    is_expired: connection.is_expired(),
                    reconnects_from_email: at_the_bank,
                    url: format!("{url}?{utm}"),
                }
            })
            .collect();
        let subject = self.subject(&lines);
        let body = views::drip_bank_reconnect(&lines, &self.user.name, &subject, &banks);

        Ok(body.into_message(replying_message(subject), &lines))
    }
}

impl PortOf for BankReconnectEmail {
    const STORED_CLASS: &'static str = "App\\Mail\\Drip\\BankReconnectEmail";
}

/// The day's medals in one message, with a picture of the first few
/// (`App\Mail\Drip\AchievementsEmail`). Amounts are written out: an inbox is the reader's own.
///
/// The pictures ride inside the message, named after their medal: they are drawn on the private
/// disk, and an inbox has no session to prove it may read one. PHP draws them while rendering the
/// queued mail; here they are drawn as the mail is built, in the same language, before it is queued.
// @parity mailable:App\Mail\Drip\AchievementsEmail
#[derive(Clone, Debug, Serialize)]
pub struct AchievementsEmail {
    pub user: User,
    /// How many medals the job handed over, which the subject counts.
    pub announced: usize,
    pub medals: Vec<views::MedalLine>,
    pub unsubscribe_url: String,
}

impl AchievementsEmail {
    /// How many medals the message carries a picture of: past a handful an email is a download.
    const MAX_CARDS: usize = 3;
    const CAMPAIGN: &'static str = "achievements";

    /// The message for `achievements`, oldest first, drawing the first few as cards in the default
    /// shape and skin (light 4:5, the file the share dialog serves). A card that can't be drawn is
    /// reported and costs the picture, not the message.
    ///
    /// # Errors
    ///
    /// Fails when the plan can't be read or the unsubscribe link can't be signed (no `APP_KEY`),
    /// and, as PHP's subject does, when the one medal announced is not in the catalog.
    pub async fn new(user: User, achievements: &[Achievement]) -> laravel::Result<Self> {
        let language = user.preferred_locale().to_owned();
        let lines = Translations::of(&language);
        let format_locale = user.formatting_locale();
        let pro = user.has_pro_plan().await?;
        let mut medals = Vec::new();

        for (index, achievement) in achievements.iter().enumerate() {
            let Some(definition) = catalog::find(&achievement.key) else {
                continue;
            };
            let card = Card {
                user_id: user.id,
                achieved_on: achievement.achieved_on,
                definition,
                currency: catalog::currency_for(&user.currency_code),
                language: &language,
                format_locale: &format_locale,
                format: CardFormat::default(),
                theme: CardTheme::default(),
                amount: true,
                pro,
            };
            let picture = if index < Self::MAX_CARDS {
                Self::picture(&achievement.key, &card).await
            } else {
                None
            };

            medals.push(views::MedalLine {
                name: lines.get(definition.name),
                milestone: progress::write(
                    progress::milestone(definition, &user.currency_code).as_ref(),
                    &format_locale,
                    &lines,
                ),
                rarity: lines.get(definition.rarity.label()),
                picture,
            });
        }

        // PHP's subject reads the first line's name, which isn't there.
        if achievements.len() == 1 && medals.is_empty() {
            return Err(laravel::Error::msg("the medal announced is not in the catalog"));
        }

        let unsubscribe_url =
            laravel::url::signed_route(email_unsubscribe::achievements, [("user", user.id.to_string())])?;

        Ok(Self {
            user,
            announced: achievements.len(),
            medals,
            unsubscribe_url,
        })
    }

    /// The card drawn, or `None` reported when the browser can't draw it.
    async fn picture(key: &str, card: &Card<'_>) -> Option<views::MedalPicture> {
        match card.path().await {
            Ok(path) => Some(views::MedalPicture {
                content_id: Self::content_id(key),
                file_name: format!("{key}.png"),
                path,
            }),
            Err(error) => {
                laravel::report(error);
                None
            }
        }
    }

    /// The name a picture is referenced by: PHP names the attachment `<medal>.png` and Symfony
    /// swaps that for a generated content ID as it sends. The framework takes the content ID as
    /// given, and only letters, digits, `_` and `-`, so the medal's key is spelled with dashes.
    #[must_use]
    pub fn content_id(key: &str) -> String {
        format!("{}-png", key.replace('.', "-"))
    }
}

impl Mailable for AchievementsEmail {
    fn build(&self) -> laravel::Result<Message> {
        let lines = Translations::of(self.user.preferred_locale());
        let subject = match (self.announced, self.medals.first()) {
            (1, Some(medal)) => lines.line_with("You unlocked :achievement", &[("achievement", &medal.name)]),
            _ => lines.line_with(
                "You unlocked :count achievements",
                &[("count", &self.announced.to_string())],
            ),
        };
        let body = views::drip_achievements(
            &lines,
            &self.user.name,
            &self.medals,
            &campaign_link("/progress", Self::CAMPAIGN, "progress"),
            &self.unsubscribe_url,
        );
        let mut envelope = one_click_unsubscribe(message(subject), &self.unsubscribe_url);
        for picture in self.medals.iter().filter_map(|medal| medal.picture.as_ref()) {
            envelope = envelope.embed(
                picture.content_id.clone(),
                Attachment::from_storage_disk(card::DISK, picture.path.clone())
                    .name(picture.file_name.clone())
                    .content_type("image/png"),
            );
        }

        Ok(body.into_message(envelope, &lines))
    }
}

impl PortOf for AchievementsEmail {
    const STORED_CLASS: &'static str = "App\\Mail\\Drip\\AchievementsEmail";
}

/// `DunningEmail::utmParameters()`: every link of the two dunning emails says which step it was in.
fn dunning_utm(step: DunningStep) -> String {
    format!("{}&utm_content={}", utm_parameters("dunning"), step.as_str())
}

/// What both dunning emails say of `invoice` in the reader's language: `DunningEmail::contentData()`.
fn dunning_notice<'a>(
    lines: &Translations,
    user: &'a User,
    invoice: &FailedInvoice,
    step: DunningStep,
) -> views::DunningNotice<'a> {
    let plan = match invoice.billing_interval.as_deref() {
        Some("year") => "Whisper Money annual plan",
        Some("month") => "Whisper Money monthly plan",
        _ => "Whisper Money plan",
    };

    views::DunningNotice {
        user_name: &user.name,
        amount: figures::money_in(
            i64::from(invoice.amount_due),
            &invoice.currency,
            &user.formatting_locale(),
            None,
        ),
        plan_name: lines.get(plan),
        is_first_charge_after_trial: invoice.is_first_charge_after_trial,
        step,
    }
}

/// The card was declined: Stripe will retry, and a new card can be given meanwhile
/// (`App\Mail\Drip\PaymentFailedEmail`).
// @parity mailable:App\Mail\Drip\PaymentFailedEmail
#[derive(Clone, Debug, Serialize)]
pub struct PaymentFailedEmail {
    pub user: User,
    pub invoice: FailedInvoice,
    pub step: DunningStep,
}

impl Mailable for PaymentFailedEmail {
    fn build(&self) -> laravel::Result<Message> {
        let lines = Translations::of(self.user.preferred_locale());
        let subject = match self.step {
            DunningStep::FinalNotice => "Last notice: update your card to keep Whisper Money",
            DunningStep::Reminder | DunningStep::SecondReminder => {
                "Reminder: your Whisper Money payment is still pending"
            }
            DunningStep::First if self.invoice.is_first_charge_after_trial => {
                "Your first Whisper Money payment didn't go through"
            }
            DunningStep::First => "Your Whisper Money payment didn't go through",
        };
        // Straight to "update payment method" in Stripe's billing portal.
        let update_payment_url = format!(
            "{}?{}&flow=payment_method_update",
            laravel::url::to("/settings/billing/portal"),
            dunning_utm(self.step)
        );
        let notice = dunning_notice(&lines, &self.user, &self.invoice, self.step);
        let body = views::drip_payment_failed(&lines, &notice, &update_payment_url);

        Ok(body.into_message(replying_message(lines.get(subject)), &lines))
    }
}

impl PortOf for PaymentFailedEmail {
    const STORED_CLASS: &'static str = "App\\Mail\\Drip\\PaymentFailedEmail";
}

/// The bank holds the payment until the reader confirms it
/// (`App\Mail\Drip\PaymentActionRequiredEmail`).
// @parity mailable:App\Mail\Drip\PaymentActionRequiredEmail
#[derive(Clone, Debug, Serialize)]
pub struct PaymentActionRequiredEmail {
    pub user: User,
    pub invoice: FailedInvoice,
    pub step: DunningStep,
}

impl Mailable for PaymentActionRequiredEmail {
    fn build(&self) -> laravel::Result<Message> {
        let lines = Translations::of(self.user.preferred_locale());
        let subject = match self.step {
            DunningStep::FinalNotice => "Last notice: confirm your Whisper Money payment",
            DunningStep::Reminder | DunningStep::SecondReminder => "Reminder: confirm your Whisper Money payment",
            DunningStep::First => "Your bank needs you to confirm your Whisper Money payment",
        };
        // Without a payment to confirm (Stripe couldn't be asked for it), the billing portal is the
        // next best place: it can pay the open invoice and runs the bank's check itself.
        let utm = dunning_utm(self.step);
        let confirm_url = self
            .invoice
            .confirmation_url(Some(&utm))
            .unwrap_or_else(|| format!("{}?{utm}", laravel::url::to("/settings/billing/portal")));
        let notice = dunning_notice(&lines, &self.user, &self.invoice, self.step);
        let body = views::drip_payment_action_required(&lines, &notice, &confirm_url);

        Ok(body.into_message(replying_message(lines.get(subject)), &lines))
    }
}

impl PortOf for PaymentActionRequiredEmail {
    const STORED_CLASS: &'static str = "App\\Mail\\Drip\\PaymentActionRequiredEmail";
}

fn written_out(charge: Option<&Charge>) -> Option<String> {
    charge.map(|charge| money::format(charge.amount, &charge.currency))
}

/// The trial is about to end and the first charge follows (`App\Mail\Drip\TrialEndingEmail`).
// @parity mailable:App\Mail\Drip\TrialEndingEmail
#[derive(Clone, Debug, Serialize)]
pub struct TrialEndingEmail {
    pub user: User,
    #[serde(rename = "trialEndsAt")]
    pub trial_ends_at: Timestamp,
    /// What Stripe will charge, or none to name the date without a figure.
    pub charge: Option<Charge>,
    /// What `TrialProgress` counts, or null.
    #[serde(skip)]
    progress: Value,
}

impl TrialEndingEmail {
    /// # Errors
    ///
    /// Fails when the trial's progress can't be counted.
    pub async fn new(user: User, trial_ends_at: Timestamp, charge: Option<Charge>) -> laravel::Result<Self> {
        let progress = match user.default_subscription().await? {
            Some(subscription) => trial_progress::count(&user, &subscription).await?,
            None => Value::Null,
        };

        Ok(Self {
            user,
            trial_ends_at,
            charge,
            progress,
        })
    }
}

impl Mailable for TrialEndingEmail {
    fn build(&self) -> laravel::Result<Message> {
        let language = self.user.preferred_locale();
        let lines = Translations::of(language);
        let date = self
            .user
            .local_date_in(self.trial_ends_at, self.user.preferred_locale());
        let link = |path: &str, content: &str| with_utm(&laravel::url::to(path), "trial-ending", content);
        let body = views::drip_trial_ending(
            &lines,
            &views::TrialEnding {
                user_name: &self.user.name,
                date: &date,
                amount: written_out(self.charge.as_ref()).as_deref(),
                synced: self.progress["synced"]
                    .as_i64()
                    .map(|synced| figures::count(synced, language)),
                categorized_percent: self.progress["categorizedPercent"].as_i64().unwrap_or(0),
                app_url: &link("/dashboard", "open-app"),
                portal_url: &link("/settings/billing/portal", "billing-portal"),
            },
        );
        let subject = lines.line_with("Your free trial ends on :date", &[("date", &date)]);

        Ok(body.into_message(replying_message(subject), &lines))
    }
}

impl PortOf for TrialEndingEmail {
    const STORED_CLASS: &'static str = "App\\Mail\\Drip\\TrialEndingEmail";
}

/// The trial is about to end and stops there, unless the reader takes the cancellation back
/// (`App\Mail\Drip\TrialEndingCanceledEmail`).
// @parity mailable:App\Mail\Drip\TrialEndingCanceledEmail
#[derive(Clone, Debug, Serialize)]
pub struct TrialEndingCanceledEmail {
    pub user: User,
    #[serde(rename = "trialEndsAt")]
    pub trial_ends_at: Timestamp,
    #[serde(skip)]
    accounts_count: u64,
    #[serde(skip)]
    transactions_count: u64,
    #[serde(skip)]
    offers_trial_extension: bool,
}

impl TrialEndingCanceledEmail {
    /// # Errors
    ///
    /// Fails when what the reader set up, or their subscription, can't be read.
    pub async fn new(user: User, trial_ends_at: Timestamp) -> laravel::Result<Self> {
        Ok(Self {
            accounts_count: user.accounts().count().await?,
            transactions_count: user
                .transactions()
                .filter(Transaction::without_estimates())
                .count()
                .await?,
            offers_trial_extension: extendable_canceled_trial(&user).await?.is_some(),
            user,
            trial_ends_at,
        })
    }
}

impl Mailable for TrialEndingCanceledEmail {
    fn build(&self) -> laravel::Result<Message> {
        let language = self.user.preferred_locale();
        let lines = Translations::of(language);
        let link = |path: &str, content: &str| with_utm(&laravel::url::to(path), "trial-ending-canceled", content);
        let set_up = figures::counted(
            [
                (":count account|:count accounts", self.accounts_count),
                (":count transaction|:count transactions", self.transactions_count),
            ],
            &lines,
            language,
        );
        let extend_url = link("/settings/billing/extend-trial", "extend-trial");
        let body = views::drip_trial_ending_canceled(
            &lines,
            &self.user.name,
            &self
                .user
                .local_date_in(self.trial_ends_at, self.user.preferred_locale()),
            &set_up,
            &link("/settings/billing", "keep-plan"),
            self.offers_trial_extension
                .then_some((TRIAL_EXTENSION_DAYS, extend_url.as_str())),
        );

        Ok(body.into_message(
            replying_message(lines.get("Your Standard trial ends in 3 days")),
            &lines,
        ))
    }
}

impl PortOf for TrialEndingCanceledEmail {
    const STORED_CLASS: &'static str = "App\\Mail\\Drip\\TrialEndingCanceledEmail";
}

/// The yearly plan is about to renew: the date, the charge, and what the year left in the app
/// (`App\Mail\Drip\AnnualRenewalEmail`).
// @parity mailable:App\Mail\Drip\AnnualRenewalEmail
#[derive(Clone, Debug, Serialize)]
pub struct AnnualRenewalEmail {
    pub user: User,
    #[serde(rename = "renewsAt")]
    pub renews_at: Timestamp,
    #[serde(rename = "amountInCents")]
    pub amount_in_cents: i64,
    pub currency: String,
    #[serde(skip)]
    recap: Vec<String>,
}

impl AnnualRenewalEmail {
    /// # Errors
    ///
    /// Fails when the year's figures can't be counted.
    pub async fn new(
        user: User,
        renews_at: Timestamp,
        amount_in_cents: i64,
        currency: String,
    ) -> laravel::Result<Self> {
        let language = user.preferred_locale();
        let renewal = renews_at.to_zoned_datetime(laravel::time::tz::TimeZone::UTC).datetime();
        let since = utc(add_months_overflowing(renewal.date(), -12).to_datetime(renewal.time()));
        let recap = year_in_review::lines_for(&user, since, &Translations::of(language), language).await?;

        Ok(Self {
            user,
            renews_at,
            amount_in_cents,
            currency,
            recap,
        })
    }
}

impl Mailable for AnnualRenewalEmail {
    fn build(&self) -> laravel::Result<Message> {
        let lines = Translations::of(self.user.preferred_locale());
        let date = self.user.local_date_in(self.renews_at, self.user.preferred_locale());
        let body = views::drip_annual_renewal(
            &lines,
            &self.user.name,
            &date,
            &figures::money_in(
                self.amount_in_cents,
                &self.currency,
                &self.user.formatting_locale(),
                None,
            ),
            &self.recap,
            &with_utm(
                &laravel::url::to("/settings/billing"),
                "annual-renewal",
                "billing-settings",
            ),
        );
        let subject = lines.line_with("Your Whisper Money annual plan renews on :date", &[("date", &date)]);

        Ok(body.into_message(replying_message(subject), &lines))
    }
}

impl PortOf for AnnualRenewalEmail {
    const STORED_CLASS: &'static str = "App\\Mail\\Drip\\AnnualRenewalEmail";
}

/// The pause is about to end, and the plan is charged again
/// (`App\Mail\Drip\SubscriptionResumingEmail`).
// @parity mailable:App\Mail\Drip\SubscriptionResumingEmail
#[derive(Clone, Debug, Serialize)]
pub struct SubscriptionResumingEmail {
    pub user: User,
    #[serde(rename = "resumesAt")]
    pub resumes_at: Timestamp,
    /// What Stripe will charge, or none to name the date without a figure.
    pub charge: Option<Charge>,
}

impl Mailable for SubscriptionResumingEmail {
    fn build(&self) -> laravel::Result<Message> {
        let lines = Translations::of(self.user.preferred_locale());
        let date = self.user.local_date_in(self.resumes_at, self.user.preferred_locale());
        let body = views::drip_subscription_resuming(
            &lines,
            &self.user.name,
            &date,
            written_out(self.charge.as_ref()).as_deref(),
            &with_utm(
                &laravel::url::to("/settings/billing"),
                "subscription-resuming",
                "billing",
            ),
        );
        let subject = lines.line_with("Your Whisper Money plan resumes on :date", &[("date", &date)]);

        Ok(body.into_message(replying_message(subject), &lines))
    }
}

impl PortOf for SubscriptionResumingEmail {
    const STORED_CLASS: &'static str = "App\\Mail\\Drip\\SubscriptionResumingEmail";
}

// @parity mailable:App\Mail\Drip\SubscriptionCancelledEmail
marketing_drip_email! {
    /// To someone who paid and lost the plan: a code to come back
    /// (`App\Mail\Drip\SubscriptionCancelledEmail`).
    SubscriptionCancelledEmail => "App\\Mail\\Drip\\SubscriptionCancelledEmail"
}

impl Mailable for SubscriptionCancelledEmail {
    fn build(&self) -> laravel::Result<Message> {
        let lines = Translations::of(self.user.preferred_locale());
        let body = views::drip_subscription_cancelled(&lines, &self.user.name, &app_link("/subscribe"));

        Ok(marketing_message(
            &self.unsubscribe,
            &lines,
            lines.get("We're sorry to see you go"),
            body,
            true,
        ))
    }
}

// @parity mailable:App\Mail\Drip\CancelledBeforePayingEmail
marketing_drip_email! {
    /// To someone who left before the first payment (`App\Mail\Drip\CancelledBeforePayingEmail`).
    CancelledBeforePayingEmail => "App\\Mail\\Drip\\CancelledBeforePayingEmail"
}

impl Mailable for CancelledBeforePayingEmail {
    fn build(&self) -> laravel::Result<Message> {
        Ok(what_was_missing(
            &self.user,
            &self.unsubscribe,
            "Hi! It's Víctor and Álvaro, the founders of Whisper Money. We saw your subscription ended before your first payment, and we wanted to ask you personally: what was missing?",
            "Thank you for giving Whisper Money a try.",
        ))
    }
}

// @parity mailable:App\Mail\Drip\CancelledAfterPayingEmail
marketing_drip_email! {
    /// To someone who paid and left by their own choice (`App\Mail\Drip\CancelledAfterPayingEmail`).
    CancelledAfterPayingEmail => "App\\Mail\\Drip\\CancelledAfterPayingEmail"
}

impl Mailable for CancelledAfterPayingEmail {
    fn build(&self) -> laravel::Result<Message> {
        Ok(what_was_missing(
            &self.user,
            &self.unsubscribe,
            "Hi! It's Víctor and Álvaro, the founders of Whisper Money. We saw you cancelled your subscription, and we wanted to ask you personally: what was missing?",
            "Thank you for the time you spent with Whisper Money, and for supporting it while you did.",
        ))
    }
}

/// `WhatWasMissingEmail`: the question both share, between an opening and a thanks of their own.
fn what_was_missing(user: &User, unsubscribe: &MarketingUnsubscribe, intro: &str, thanks: &str) -> Message {
    let lines = Translations::of(user.preferred_locale());
    let body = views::drip_what_was_missing(&lines, &user.name, intro, thanks);

    marketing_message(unsubscribe, &lines, lines.get("What was missing?"), body, true)
}

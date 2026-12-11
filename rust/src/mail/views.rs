//! The markdown mail views, one function per Blade view of the PHP app, in the reader's language.
//! The mailables and notifications fill them; `rust/tests/mail.rs` renders them against PHP's.

use laravel::time::civil::Date;

use super::inline_css;
use super::markdown::{ButtonColor, MarkdownMail, escape};
use crate::enums::BudgetNotificationType;
use crate::locale::Translations;
use crate::support::dates::short_month_day;

/// `resources/views/mail/onboarding-import-link.blade.php`.
#[must_use]
pub fn onboarding_import_link(lines: &Translations, user_name: &str, url: &str, days: i64) -> MarkdownMail {
    MarkdownMail::new()
        .heading(&lines.get("Import your history from your computer"))
        .line(&lines.get("Hi :name,").replace(":name", user_name))
        .line(&lines.get("Here is the link you asked for. Open it on your computer, download your transactions from your bank's website, and drop the file in. We take you straight back to the account you were importing into."))
        .button(&lines.get("Import my transactions"), url, ButtonColor::Primary)
        .line(
            &lines
                .get("The link works for :days days and only for you: you may be asked to log in first.")
                .replace(":days", &days.to_string()),
        )
        .lines(&founders_signature(lines))
}

/// `resources/views/mail/verify-email.blade.php`.
#[must_use]
pub fn verify_email(lines: &Translations, user_name: &str, url: &str) -> MarkdownMail {
    let (markdown, text) = trouble_clicking(
        &escape(&lines.get("If you're having trouble clicking the \"Verify Email Address\" button, copy and paste the URL below into your web browser:")),
        url,
    );

    MarkdownMail::new()
        .heading(&lines.get("Verify your email, :name!").replace(":name", user_name))
        .line(&lines.get("Thanks for signing up — we just need you to verify your email address to get started."))
        .line(&lines.get("Once verified, you'll be able to start tracking your finances with full privacy."))
        .button(&lines.get("Verify Email Address"), url, ButtonColor::Primary)
        .line(&lines.get("If you didn't create a Whisper Money account, you can safely ignore this email."))
        .lines(&founders_signature(lines))
        .subcopy_in_body(&markdown, &text)
}

/// Laravel's `notifications::email` view as `Illuminate\Auth\Notifications\ResetPassword` fills it.
#[must_use]
pub fn reset_password(lines: &Translations, url: &str, expiry_minutes: i64) -> MarkdownMail {
    let action = lines.get("Reset Password");
    // `@lang()` echoes the sentence as it is, without escaping it.
    let (markdown, text) = trouble_clicking(
        &lines
            .get("If you're having trouble clicking the \":actionText\" button, copy and paste the URL below\ninto your web browser:")
            .replace(":actionText", &action),
        url,
    );

    MarkdownMail::new()
        .heading(&lines.get("Hello!"))
        .line(&lines.get("You are receiving this email because we received a password reset request for your account."))
        .button(&action, url, ButtonColor::Primary)
        .line(
            &lines
                .get("This password reset link will expire in :count minutes.")
                .replace(":count", &expiry_minutes.to_string()),
        )
        .line(&lines.get("If you did not request a password reset, no further action is required."))
        .lines(&[&lines.get("Regards,"), &laravel::config().app.name])
        .subcopy_slot(&markdown, &text)
}

/// What `mail.budget-notification` shows: the figures already formatted with `Money::format()`.
#[derive(Clone, Debug)]
pub struct BudgetNotice<'a> {
    pub kind: BudgetNotificationType,
    pub user_name: &'a str,
    pub budget_name: &'a str,
    pub budget_url: &'a str,
    pub settings_url: &'a str,
    pub transaction: Option<NoticeTransaction<'a>>,
    pub period: (Date, Date),
    pub spent: String,
    pub limit: Option<NoticeLimit>,
}

/// The transaction a new-transaction email is about.
#[derive(Clone, Debug)]
pub struct NoticeTransaction<'a> {
    pub description: &'a str,
    /// The owner's share of it.
    pub amount: String,
}

/// A limited budget's limit, and what is left of it or by how much it was passed.
#[derive(Clone, Debug)]
pub struct NoticeLimit {
    pub allocated: String,
    pub remaining: String,
    pub is_over: bool,
}

/// A row of a budget email's table. A `padded` label is written inside an `@if`, which pads it
/// with a space each side.
struct Row {
    label: String,
    value: String,
    padded: bool,
}

impl Row {
    fn new(label: String, value: String) -> Self {
        Self {
            label,
            value,
            padded: false,
        }
    }
}

/// `resources/views/mail/budget-notification.blade.php`, in `language`.
#[must_use]
pub fn budget_notification(lines: &Translations, language: &str, notice: &BudgetNotice<'_>) -> MarkdownMail {
    let greeting = match notice.kind {
        BudgetNotificationType::NewTransaction => "Hi :name, a new transaction was added to your budget:",
        BudgetNotificationType::CloseToLimit => {
            "Hi :name, this budget is getting close to its limit for the current period."
        }
        BudgetNotificationType::OverLimit => "Hi :name, this budget has gone over its limit for the current period.",
    };
    let mut mail = MarkdownMail::new()
        .heading(&lines.get(notice.kind.title()).replace(":budget", notice.budget_name))
        .line(&lines.get(greeting).replace(":name", notice.user_name));

    if let Some(transaction) = &notice.transaction {
        let shown = if transaction.description.is_empty() {
            lines.get("Transaction")
        } else {
            transaction.description.to_owned()
        };
        let amount = format!("**{}**", transaction.amount);
        mail = table(mail, lines.get("Transaction"), &[Row::new(shown, amount)]);
    }

    let (start, end) = notice.period;
    let period = format!(
        "{} – {}",
        short_month_day(start, language),
        short_month_day(end, language)
    );
    let mut rows = vec![
        Row::new(lines.get("Period"), period),
        Row::new(lines.get("Spent"), notice.spent.clone()),
    ];
    if let Some(limit) = &notice.limit {
        rows.push(Row::new(lines.get("Limit"), limit.allocated.clone()));
        rows.push(Row {
            label: lines.get(if limit.is_over { "Over by" } else { "Available" }),
            value: format!("**{}**", limit.remaining),
            padded: true,
        });
    }
    mail = table(mail, lines.get("Budget status"), &rows);

    let subcopy = lines
        .get("Don't want these emails? Manage notifications in [notification settings](:url).")
        .replace(":url", notice.settings_url);

    mail.button(&lines.get("View Budget"), notice.budget_url, ButtonColor::Primary)
        .lines(&founders_signature(lines))
        .subcopy_slot(&escape(&subcopy), &subcopy)
}

/// A two-column table with a titled first column and right-aligned values.
fn table(mail: MarkdownMail, title: String, rows: &[Row]) -> MarkdownMail {
    let row = |label: &str, value: &str, padded: bool| {
        if padded {
            format!("|  {label}  | {value} |")
        } else {
            format!("| {label} | {value} |")
        }
    };
    let mut markdown = vec![format!("| {} | |", escape(&title)), "| :--- | ---: |".to_owned()];
    let mut text = vec![format!("| {title} | |"), "| :--- | ---: |".to_owned()];
    for Row { label, value, padded } in rows {
        markdown.push(row(&escape(label), &escape(value), *padded));
        text.push(row(label, value, *padded));
    }

    mail.table(&markdown, &text)
}

/// The fine print under a button: the sentence, as the view writes it, then the link spelled out,
/// `<span class="break-all">[{{ $url }}]({{ $url }})</span>`; as markdown and as text.
fn trouble_clicking(sentence: &str, url: &str) -> (String, String) {
    let shown = url.replace("mailto:", "").replace("tel:", "");
    let markdown = format!(
        "{sentence} <span class=\"break-all\">[{}]({})</span>",
        escape(&shown),
        escape(url)
    );
    let text = format!("{} [{shown}]({url})", inline_css::decode(sentence));

    (markdown, text)
}

/// `Best,` and who it is from, under every mail the founders sign.
fn founders_signature(lines: &Translations) -> [String; 3] {
    [
        lines.get("Best,"),
        lines.get("Álvaro & Víctor"),
        lines.get("Founders of Whisper Money"),
    ]
}

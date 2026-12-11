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
    /// The transaction's description and the owner's share of it.
    pub transaction: Option<(&'a str, String)>,
    pub period: (Date, Date),
    pub spent: String,
    /// The limit, what is left of it (or by how much it was passed) and whether it was.
    pub limit: Option<(String, String, bool)>,
}

/// `resources/views/mail/budget-notification.blade.php`, in `language`.
#[must_use]
pub fn budget_notification(lines: &Translations, language: &str, notice: &BudgetNotice<'_>) -> MarkdownMail {
    let (title, greeting) = match notice.kind {
        BudgetNotificationType::NewTransaction => (
            "New transaction in \":budget\"",
            "Hi :name, a new transaction was added to your budget:",
        ),
        BudgetNotificationType::CloseToLimit => (
            "\":budget\" is close to its limit",
            "Hi :name, this budget is getting close to its limit for the current period.",
        ),
        BudgetNotificationType::OverLimit => (
            "\":budget\" is over its limit",
            "Hi :name, this budget has gone over its limit for the current period.",
        ),
    };
    let mut mail = MarkdownMail::new()
        .heading(&lines.get(title).replace(":budget", notice.budget_name))
        .line(&lines.get(greeting).replace(":name", notice.user_name));

    if let Some((description, amount)) = &notice.transaction {
        let shown = if description.is_empty() {
            lines.get("Transaction")
        } else {
            (*description).to_owned()
        };
        mail = table(
            mail,
            lines.get("Transaction"),
            &[(false, shown, format!("**{amount}**"))],
        );
    }

    let (start, end) = notice.period;
    let mut rows = vec![
        (
            false,
            lines.get("Period"),
            format!(
                "{} – {}",
                short_month_day(start, language),
                short_month_day(end, language)
            ),
        ),
        (false, lines.get("Spent"), notice.spent.clone()),
    ];
    if let Some((allocated, remaining, is_over)) = &notice.limit {
        rows.push((false, lines.get("Limit"), allocated.clone()));
        let label = lines.get(if *is_over { "Over by" } else { "Available" });
        rows.push((true, label, format!("**{remaining}**")));
    }
    mail = table(mail, lines.get("Budget status"), &rows);

    let subcopy = lines
        .get("Don't want these emails? Manage notifications in [notification settings](:url).")
        .replace(":url", notice.settings_url);

    mail.button(&lines.get("View Budget"), notice.budget_url, ButtonColor::Primary)
        .lines(&founders_signature(lines))
        .subcopy_slot(&escape(&subcopy), &subcopy)
}

/// A two-column table with a titled first column and right-aligned values. A row marked `true`
/// has its label written inside an `@if`, which pads it with a space each side.
fn table(mail: MarkdownMail, title: String, rows: &[(bool, String, String)]) -> MarkdownMail {
    let row = |label: &str, value: &str, padded: bool| {
        if padded {
            format!("|  {label}  | {value} |")
        } else {
            format!("| {label} | {value} |")
        }
    };
    let mut markdown = vec![format!("| {} | |", escape(&title)), "| :--- | ---: |".to_owned()];
    let mut text = vec![format!("| {title} | |"), "| :--- | ---: |".to_owned()];
    for (padded, label, value) in rows {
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

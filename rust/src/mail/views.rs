//! The markdown mail views, one function per Blade view of the PHP app, in the reader's language.
//! The mailables and notifications fill them; `rust/tests/mail.rs` renders them against PHP's.

use super::inline_css;
use super::markdown::{ButtonColor, MarkdownMail, escape};
use crate::locale::Translations;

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

//! `App\Console\Commands\SendUserEmailsReportCommand`.

use laravel::console::{Console, command};
use laravel::mail;

use crate::config::mail::ReportRecipients;
use crate::mail::UserEmailsReportEmail;
use crate::models::User;
use crate::models::concerns::SoftDeletes;

/// Email a CSV with every active user's email address to the owners.
// @parity command:email:user-emails-report
#[command("email:user-emails-report")]
pub async fn send_user_emails_report(console: &mut Console) -> laravel::Result<u8> {
    let recipients = ReportRecipients::all().await?;
    if recipients.is_empty() {
        console.error("REPORT_RECIPIENTS is not configured. Skipping the user emails report.");

        return Ok(1);
    }

    let emails: Vec<String> = User::query()
        .filter(User::not_deleted())
        .order_by(User::created_at)
        .pluck(User::email)
        .await?;
    let file_name = format!("user-emails-{}.csv", laravel::now().date());
    let count = emails.len();

    mail::to(recipients)
        .send(UserEmailsReportEmail {
            csv: to_csv(&emails),
            user_count: count,
            file_name: file_name.clone(),
        })
        .await?;

    console.info(format!("Sent {count} user email(s) as {file_name}."));

    Ok(0)
}

/// One `email` column, as `fputcsv(…, escape: '')` writes it: a field holding a delimiter, a quote,
/// a line break, a tab or a space is quoted, its quotes doubled.
fn to_csv(emails: &[String]) -> String {
    std::iter::once("email")
        .chain(emails.iter().map(String::as_str))
        .map(|field| {
            if field.contains([',', '"', '\n', '\r', '\t', ' ']) {
                format!("\"{}\"\n", field.replace('"', "\"\""))
            } else {
                format!("{field}\n")
            }
        })
        .collect()
}

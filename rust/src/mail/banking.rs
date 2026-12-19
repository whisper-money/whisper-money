//! The mails a bank connection's sync sends: the connection expired or its credentials stopped
//! working, and the day's digest of the transactions the banks sent.
//!
//! Queued on [`crate::queue::EMAILS`] through the framework's delivery job, as every ported mail is
//! (see [`super::OnboardingImportLinkEmail`]).

use laravel::mail::{Mailable, Message};
use serde::Serialize;
use serde_json::{Map, Value};

use super::markdown::{ButtonColor, MarkdownMail, escape};
use super::views::founders_signature;
use crate::locale::Translations;
use crate::models::{BankingConnection, User};
use crate::parity::PortOf;
use crate::support::php_value;

/// The user has to reconnect a bank whose consent ran out.
// @parity mailable:App\Mail\BankingConnectionExpiredEmail
#[derive(Clone, Debug, Serialize)]
pub struct BankingConnectionExpiredEmail {
    pub user: User,
    #[serde(rename = "bankingConnection")]
    pub banking_connection: BankingConnection,
}

impl Mailable for BankingConnectionExpiredEmail {
    fn build(&self) -> laravel::Result<Message> {
        let lines = Translations::of(self.user.preferred_locale());
        let provider = [("provider", self.banking_connection.aspsp_name.as_str())];
        let reconnect_url = laravel::url::to(&format!(
            "/open-banking/connections/{}/reconnect",
            self.banking_connection.id
        ));
        let message = Message::new().subject(lines.line_with("Action required: reconnect :provider", &provider));

        Ok(MarkdownMail::new()
            .heading(&lines.line_with("Reconnect your :provider account", &provider))
            .line(&lines.line_with("Hi :name,", &[("name", &self.user.name)]))
            .line(&lines.line_with(
                "Your :provider connection has expired, so we cannot sync new transactions until you reconnect it.",
                &provider,
            ))
            .button(&lines.get("Reconnect Account"), &reconnect_url, ButtonColor::Primary)
            .line(&lines.line_with(
                "If the button does not work, open your connection settings and reconnect :provider from there.",
                &provider,
            ))
            .lines(&founders_signature(&lines))
            .into_message(message, &lines))
    }
}

/// An API-key provider refused the credentials the user gave it.
// @parity mailable:App\Mail\BankingConnectionAuthFailedEmail
#[derive(Clone, Debug, Serialize)]
pub struct BankingConnectionAuthFailedEmail {
    pub user: User,
    #[serde(rename = "bankingConnection")]
    pub banking_connection: BankingConnection,
}

impl Mailable for BankingConnectionAuthFailedEmail {
    fn build(&self) -> laravel::Result<Message> {
        let lines = Translations::of(self.user.preferred_locale());
        let provider = [("provider", self.banking_connection.aspsp_name.as_str())];
        let message =
            Message::new().subject(lines.line_with("Action required: :provider connection needs attention", &provider));

        Ok(MarkdownMail::new()
            .heading(&lines.line_with("Your :provider connection needs attention", &provider))
            .line(&lines.line_with("Hi :name,", &[("name", &self.user.name)]))
            .line(&lines.line_with(
                "We were unable to sync your :provider connection because your credentials appear to have expired or been revoked.",
                &provider,
            ))
            .line(&lines.line_with(
                "To fix this, generate a new API token from your :provider account and update it in your connection settings.",
                &provider,
            ))
            .button(
                &lines.get("Update Credentials"),
                &laravel::url::to("/settings/connections"),
                ButtonColor::Primary,
            )
            .lines(&founders_signature(&lines))
            .into_message(message, &lines))
    }
}

/// The day's digest: how many new transactions each bank sent.
// @parity mailable:App\Mail\BankTransactionsSyncedEmail
#[derive(Clone, Debug, Serialize)]
pub struct BankTransactionsSyncedEmail {
    pub user: User,
    #[serde(rename = "totalTransactions")]
    pub total_transactions: i64,
    /// Bank name to count, sorted by name.
    #[serde(rename = "transactionsPerBank")]
    pub transactions_per_bank: Map<String, Value>,
}

impl Mailable for BankTransactionsSyncedEmail {
    fn build(&self) -> laravel::Result<Message> {
        let lines = Translations::of(self.user.preferred_locale());
        let total = self.total_transactions.to_string();
        let message = Message::new()
            .subject(lines.line_with(":count new transactions synced on Whisper Money", &[("count", &total)]));
        let banks: Vec<String> = self
            .transactions_per_bank
            .iter()
            .map(|(bank, count)| {
                let count = php_value::int(count);
                let synced = lines.choice(
                    ":count new transaction|:count new transactions",
                    count,
                    &[("count", &count.to_string())],
                );
                format!("**{bank}** - {synced}")
            })
            .collect();
        let subcopy = lines.line_with(
            "Don't want these emails? Manage notifications in [account settings](:url).",
            &[("url", &laravel::url::to("/settings/account"))],
        );

        Ok(MarkdownMail::new()
            .heading(&lines.line_with("New transactions synced, :name!", &[("name", &self.user.name)]))
            .line(&lines.get("We just synced new transactions from your connected banks:"))
            .bullets(&banks)
            .button(
                &lines.get("View Transactions"),
                &laravel::url::to("/transactions"),
                ButtonColor::Primary,
            )
            .lines(&founders_signature(&lines))
            .subcopy_slot(&escape(&subcopy), &subcopy)
            .into_message(message, &lines))
    }
}

impl PortOf for BankingConnectionExpiredEmail {
    const PHP_CLASS: &'static str = "App\\Mail\\BankingConnectionExpiredEmail";
}

impl PortOf for BankingConnectionAuthFailedEmail {
    const PHP_CLASS: &'static str = "App\\Mail\\BankingConnectionAuthFailedEmail";
}

impl PortOf for BankTransactionsSyncedEmail {
    const PHP_CLASS: &'static str = "App\\Mail\\BankTransactionsSyncedEmail";
}

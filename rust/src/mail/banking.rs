//! The mails about bank connections: one expired or its credentials stopped working, the day's
//! digest of the transactions the banks sent, the month-end notice to a free user whose connections
//! were closed, and the admins' report of the bank logos that broke.
//!
//! Queued on [`crate::queue::EMAILS`] through the framework's delivery job, as every ported mail is
//! (see [`super::OnboardingImportLinkEmail`]).

use laravel::mail::{Mailable, Message};
use laravel::str::Uuid;
use serde::Serialize;
use serde_json::{Map, Value};

use super::markdown::{ButtonColor, MarkdownMail, escape};
use super::views::founders_signature;
use crate::locale::Translations;
use crate::models::{BankingConnection, User};
use crate::parity::PortOf;
use crate::support::php_value;

/// The user has to reconnect a bank whose consent ran out. PHP now sends one
/// `BankingConnectionActionRequiredEmail` for every reason, still to be ported.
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

/// An API-key provider refused the credentials the user gave it (see [`BankingConnectionExpiredEmail`]).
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

/// A free user's Enable Banking connections were closed at month end.
// @parity mailable:App\Mail\EnableBankingConnectionsCancelledEmail
#[derive(Clone, Debug, Serialize)]
pub struct EnableBankingConnectionsCancelledEmail {
    pub user: User,
    #[serde(rename = "removedConnectionsCount")]
    pub removed_connections_count: i64,
}

impl Mailable for EnableBankingConnectionsCancelledEmail {
    fn build(&self) -> laravel::Result<Message> {
        let lines = Translations::of(self.user.preferred_locale());
        let title = lines.get("Your bank connections were disconnected");

        Ok(MarkdownMail::new()
            .heading(&title)
            .line(&lines.line_with("Hi :name,", &[("name", &self.user.name)]))
            .line(&lines.choice(
                "We disconnected your bank connection to keep your account on free access. Automatic bank sync is now paused, but all your accounts, transactions, and balances remain in Whisper Money.|We disconnected your :count bank connections to keep your account on free access. Automatic bank sync is now paused, but all your accounts, transactions, and balances remain in Whisper Money.",
                self.removed_connections_count,
                &[("count", &self.removed_connections_count.to_string())],
            ))
            .line(&lines.get(
                "You can continue using the app on the free plan, and you can reconnect your bank later if you upgrade again.",
            ))
            .button(
                &lines.get("Go to Dashboard"),
                &laravel::url::to("/dashboard"),
                ButtonColor::Primary,
            )
            .lines(&founders_signature(&lines))
            .into_message(Message::new().subject(title), &lines))
    }
}

/// A bank whose logo `banks:check-logos` cleared.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ClearedLogo {
    pub id: Uuid,
    pub name: String,
    pub previous_logo: String,
}

/// The logos the weekly check cleared, for the admins. In English: it is ours, not a reader's.
// @parity mailable:App\Mail\BrokenBankLogosReportEmail
#[derive(Clone, Debug, Serialize)]
pub struct BrokenBankLogosReportEmail {
    #[serde(rename = "updatedBanks")]
    pub updated_banks: Vec<ClearedLogo>,
}

impl Mailable for BrokenBankLogosReportEmail {
    fn build(&self) -> laravel::Result<Message> {
        let lines = Translations::of("en");
        let count = self.updated_banks.len();
        let plural = if count == 1 { "" } else { "s" };
        let updated = format!("**Updated banks:** {count}");
        let list = |shown: fn(&str) -> String| {
            self.updated_banks
                .iter()
                .map(|bank| {
                    format!(
                        "- **{}** (ID: {})  \n  Previous logo: {}",
                        shown(&bank.name),
                        bank.id,
                        shown(&bank.previous_logo)
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        let intro =
            "The weekly logo validation command found broken bank logo links and replaced them with `logo = null`.";

        Ok(MarkdownMail::new()
            .heading("Weekly bank logo audit report")
            .paragraph(intro, intro)
            .paragraph(&updated, &updated)
            .paragraph(&list(escape), &list(str::to_owned))
            .lines(&["Thanks,", &laravel::config().app.name])
            .into_message(
                Message::new().subject(format!("Weekly bank logo audit: {count} broken logo{plural}")),
                &lines,
            ))
    }
}

impl PortOf for EnableBankingConnectionsCancelledEmail {
    const PHP_CLASS: &'static str = "App\\Mail\\EnableBankingConnectionsCancelledEmail";
}

impl PortOf for BrokenBankLogosReportEmail {
    const PHP_CLASS: &'static str = "App\\Mail\\BrokenBankLogosReportEmail";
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

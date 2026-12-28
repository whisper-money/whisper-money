//! The mails about bank connections: one that needs its owner, the day's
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
use crate::enums::{BankingConnectionActionReason, BankingConnectionUserAction};
use crate::locale::Translations;
use crate::models::{BankingConnection, User};
use crate::parity::PortOf;
use crate::support::loose_casts;

/// The email a connection sends its owner once, when it comes to need them
/// ([`crate::actions::open_banking::require_user_action`]): what happened varies with the reason,
/// what to do with the provider.
// @parity mailable:App\Mail\BankingConnectionActionRequiredEmail
#[derive(Clone, Debug, Serialize)]
pub struct BankingConnectionActionRequiredEmail {
    pub user: User,
    #[serde(rename = "bankingConnection")]
    pub banking_connection: BankingConnection,
    pub reason: BankingConnectionActionReason,
}

impl BankingConnectionActionRequiredEmail {
    const fn what_happened(&self) -> &'static str {
        match self.reason {
            BankingConnectionActionReason::ConsentExpired => {
                "Your :provider connection has expired, so we cannot sync new transactions."
            }
            BankingConnectionActionReason::AuthFailed => {
                "We no longer have access to your :provider account, so we cannot sync new transactions."
            }
            BankingConnectionActionReason::SyncKeepsFailing => {
                "We have not been able to sync your :provider connection for a while, so we stopped trying on our own."
            }
            BankingConnectionActionReason::BankKeepsRejecting => {
                ":provider has not accepted our syncs of your connection for over a day, so we cannot bring in new transactions."
            }
        }
    }
}

impl Mailable for BankingConnectionActionRequiredEmail {
    fn build(&self) -> laravel::Result<Message> {
        let lines = Translations::of(self.user.preferred_locale());
        let provider = [("provider", self.banking_connection.aspsp_name.as_str())];
        let mail = MarkdownMail::new()
            .heading(&lines.line_with("Your :provider connection needs attention", &provider))
            .line(&lines.line_with("Hi :name,", &[("name", &self.user.name)]))
            .line(&lines.line_with(self.what_happened(), &provider));

        let (subject, mail) = match self.banking_connection.user_action() {
            BankingConnectionUserAction::Reconnect => (
                "Action required: reconnect :provider",
                mail.line(&lines.get("Reconnect it to resume automatic syncing."))
                    .button(
                        &lines.get("Reconnect Account"),
                        &BankingConnection::reconnect_url(self.banking_connection.id),
                        ButtonColor::Primary,
                    )
                    .line(&lines.line_with(
                        "If the button does not work, open Connections in Whisper Money and reconnect :provider from there.",
                        &provider,
                    )),
            ),
            BankingConnectionUserAction::UpdateCredentials => (
                "Action required: :provider connection needs attention",
                mail.line(&lines.line_with(
                    "To fix this, generate a new API token from your :provider account and update it in Connections.",
                    &provider,
                ))
                .button(
                    &lines.get("Update Credentials"),
                    &laravel::url::to("/settings/connections"),
                    ButtonColor::Primary,
                ),
            ),
        };

        Ok(mail
            .lines(&founders_signature(&lines))
            .into_message(Message::new().subject(lines.line_with(subject, &provider)), &lines))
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
                let count = loose_casts::int(count);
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
    const STORED_CLASS: &'static str = "App\\Mail\\EnableBankingConnectionsCancelledEmail";
}

impl PortOf for BrokenBankLogosReportEmail {
    const STORED_CLASS: &'static str = "App\\Mail\\BrokenBankLogosReportEmail";
}

impl PortOf for BankingConnectionActionRequiredEmail {
    const STORED_CLASS: &'static str = "App\\Mail\\BankingConnectionActionRequiredEmail";
}

impl PortOf for BankTransactionsSyncedEmail {
    const STORED_CLASS: &'static str = "App\\Mail\\BankTransactionsSyncedEmail";
}

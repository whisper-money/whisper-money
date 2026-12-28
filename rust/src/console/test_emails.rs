//! `email:test`: one of each of the drip and dunning emails, to look at them in a real inbox.

use laravel::console::{Console, command};
use laravel::db;
use laravel::mail::{self, Mailable};
use laravel::model::create;
use laravel::time::ToSpan;

use super::console_output;
use crate::enums::{BankingConnectionActionReason, BankingProvider, DunningStep};
use crate::mail::banking::BankingConnectionActionRequiredEmail;
use crate::mail::drip::{
    AnnualRenewalEmail, BankReconnectEmail, FeedbackEmail, ImportHelpEmail, InactiveBankedEmail, InactiveNoBankEmail,
    OnboardingReminderEmail, PaymentActionRequiredEmail, PaymentFailedEmail, PromoCodeEmail, WelcomeEmail,
};
use crate::models::concerns::SoftDeletes;
use crate::models::{BankingConnection, DEFAULT_LOCALE, FailedInvoice, User};
use crate::services::while_away_recap::Recap;
use crate::support::email;

/// Send all application emails to a specific email address for testing
// @parity command:email:test
#[command("email:test")]
pub async fn send_test_emails(
    /// The email address to send all test emails to
    email: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    if !email::is_valid(&email) {
        console_output::error(console, &format!("Invalid email address: {email}"));
        return Ok(1);
    }

    console_output::info(console, &format!("Sending all test emails to: {email}"));
    console.new_line();

    let user = in_the_apps_language(reader(&email).await?);
    send_all(&mut Inbox { email, console }, &user).await?;

    console.new_line();
    console_output::info(console, "All emails sent successfully!");

    Ok(0)
}

/// The account behind the address, made for the occasion when there is none.
async fn reader(email: &str) -> laravel::Result<User> {
    let known = User::query()
        .filter(User::email.eq(email) & User::not_deleted())
        .first()
        .await?;
    if let Some(user) = known {
        return Ok(user);
    }

    create!(User {
        name: "Test User",
        email: email,
        password: "password",
    })
    .await
}

/// PHP mails the address rather than the user, so whatever language they read, the emails come in the
/// app's. Amounts keep the reader's format.
fn in_the_apps_language(user: User) -> User {
    User {
        format_locale: Some(user.formatting_locale()),
        locale: Some(DEFAULT_LOCALE.to_owned()),
        ..user
    }
}

/// Where the emails go, and where it is told how each one went.
struct Inbox<'a> {
    email: String,
    console: &'a mut Console,
}

impl Inbox<'_> {
    /// Sends the email at once, not through the queue: the sample invoices are never saved. One that
    /// can't be written or sent doesn't keep the rest from going out.
    async fn receive<M: Mailable>(&mut self, name: &str, mailable: laravel::Result<M>) {
        let sent = match mailable {
            Ok(mailable) => mail::to(&self.email).send(mailable).await.map(|_| ()),
            Err(error) => Err(error),
        };
        match sent {
            Ok(()) => console_output::info(self.console, &format!("✓ Sent: {name}")),
            Err(error) => console_output::error(self.console, &format!("✗ Failed to send {name}: {error}")),
        }
    }
}

async fn send_all(inbox: &mut Inbox<'_>, user: &User) -> laravel::Result<()> {
    let invoice = failed_invoice(user).await?;
    let reader = || user.clone();
    let banked = |new_transactions, uncategorized, spending_change| {
        let recap = Recap {
            new_transactions,
            uncategorized,
            spending_change,
        };
        InactiveBankedEmail::new(user.clone(), recap)
    };
    let payment_failed = |invoice, step| PaymentFailedEmail {
        user: user.clone(),
        invoice,
        step,
    };
    let action_required = |step| PaymentActionRequiredEmail {
        user: user.clone(),
        invoice: FailedInvoice {
            payment_intent_id: Some("pi_test".to_owned()),
            action_required_at: Some(laravel::now().timestamp()),
            ..invoice.clone()
        },
        step,
    };
    let first_charge = FailedInvoice {
        is_first_charge_after_trial: true,
        ..invoice.clone()
    };
    let renews_at = (laravel::now() + 14.days()).timestamp();

    inbox.receive("Welcome Email", WelcomeEmail::new(reader())).await;
    inbox.receive("Feedback Email", FeedbackEmail::new(reader())).await;
    inbox.receive("Import Help Email", ImportHelpEmail::new(reader())).await;
    inbox
        .receive("Onboarding Reminder Email", OnboardingReminderEmail::new(reader()))
        .await;
    inbox.receive("Promo Code Email", PromoCodeEmail::new(reader())).await;
    inbox
        .receive("Inactive No Bank Email", Ok(InactiveNoBankEmail { user: reader() }))
        .await;
    inbox.receive("Inactive Banked Email", banked(37, 5, Some(-12.0))).await;
    inbox
        .receive("Inactive Banked Email (nothing synced)", banked(0, 0, None))
        .await;
    let renewal = AnnualRenewalEmail::new(reader(), renews_at, 5394, "eur".to_owned()).await;
    inbox.receive("Annual Renewal Email", renewal).await;
    inbox
        .receive(
            "Payment Failed Email (first charge after trial)",
            Ok(payment_failed(first_charge, DunningStep::First)),
        )
        .await;
    for (name, step) in [
        ("Payment Failed Email (renewal)", DunningStep::First),
        ("Payment Failed Email (reminder)", DunningStep::Reminder),
        ("Payment Failed Email (last notice)", DunningStep::FinalNotice),
    ] {
        inbox.receive(name, Ok(payment_failed(invoice.clone(), step))).await;
    }
    for (name, step) in [
        ("Payment Action Required Email", DunningStep::First),
        ("Payment Action Required Email (last notice)", DunningStep::FinalNotice),
    ] {
        inbox.receive(name, Ok(action_required(step))).await;
    }

    let expired = broken_connection(user, BankingConnectionActionReason::ConsentExpired).await?;
    let refused = broken_connection(user, BankingConnectionActionReason::AuthFailed).await?;
    for (name, connection, reason) in [
        (
            "Banking Connection Action Required Email (expired consent)",
            &expired,
            BankingConnectionActionReason::ConsentExpired,
        ),
        (
            "Banking Connection Action Required Email (credentials)",
            &refused,
            BankingConnectionActionReason::AuthFailed,
        ),
    ] {
        let mail = BankingConnectionActionRequiredEmail {
            user: reader(),
            banking_connection: connection.clone(),
            reason,
        };
        inbox.receive(name, Ok(mail)).await;
    }
    for (name, banking_connections) in [
        ("Bank Reconnect Email (one bank)", vec![expired.health()]),
        (
            "Bank Reconnect Email (several banks)",
            vec![expired.health(), refused.health()],
        ),
    ] {
        let mail = BankReconnectEmail {
            user: reader(),
            banking_connections,
            is_follow_up: false,
        };
        inbox.receive(name, Ok(mail)).await;
    }

    Ok(())
}

/// `sampleBrokenConnection()`: a consent at BBVA that ran out, or Indexa Capital's refused key. Deleted
/// as it is made, like [`failed_invoice`].
async fn broken_connection(user: &User, reason: BankingConnectionActionReason) -> laravel::Result<BankingConnection> {
    let broken_at = laravel::now().timestamp() - (12 * 24).hours();
    let expired = reason == BankingConnectionActionReason::ConsentExpired;

    db::transaction(async |_| {
        let connection = create!(BankingConnection {
            user_id: user.id,
            provider: if expired {
                BankingProvider::EnableBanking
            } else {
                BankingProvider::IndexaCapital
            },
            aspsp_name: if expired { "BBVA" } else { "Indexa Capital" },
            aspsp_country: "ES",
            status: reason.status(),
            valid_until: expired.then_some(broken_at),
            broken_at: Some(broken_at),
        })
        .await?;
        connection.clone().delete().await?;

        Ok(connection)
    })
    .await
}

/// `sampleFailedInvoice()`. The framework only makes a model by saving it, so it is deleted in the same
/// transaction: testing the dunning emails leaves nothing behind for the reminders to pick up.
async fn failed_invoice(user: &User) -> laravel::Result<FailedInvoice> {
    db::transaction(async |_| {
        let invoice = create!(FailedInvoice {
            user_id: user.id,
            stripe_invoice_id: "in_test",
            stripe_subscription_id: "sub_test",
            amount_due: 599_u32,
            currency: "eur",
            billing_interval: "month",
            is_first_charge_after_trial: false,
            attempt_count: 1_u16,
            first_failed_at: laravel::now().timestamp(),
        })
        .await?;
        invoice.clone().delete().await?;

        Ok(invoice)
    })
    .await
}

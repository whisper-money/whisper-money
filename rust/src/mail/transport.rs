//! The transports `config/mail.php` names that the framework doesn't ship (`smtp`, `array`), and
//! the mailer every send goes through first ([`Guarded`]).

use std::time::{Duration, Instant};

use laravel::mail::{self, Address, Email, Message, SentMessage, Transport};
use laravel::rate_limit::Limit;
use laravel::task;
use laravel::time::ToSpan;
use lettre::transport::smtp::client::{Tls, TlsParameters};
use lettre::transport::smtp::extension::ClientId;
use lettre::{AsyncSmtpTransport, AsyncTransport, Tokio1Executor};

use crate::config::mail::SES;
use crate::mail::recipient_names::without_overlong_name;
use crate::models::SuppressedEmailAddress;
use crate::support::rate_limiter;

/// The mailer the app sends through: it checks each message as PHP's `MessageSending` listeners
/// do, then hands it to the mailer `MAIL_MAILER` names.
///
/// - `DropSuppressedRecipients`: a `To` address SES told us to stop mailing is dropped, and a
///   message left with nobody to go to is not sent. This covers mail that never asks
///   `User::canReceiveEmails()`, such as a verification email to an address typo'd at sign-up.
/// - `DropOverlongRecipientNames`: a recipient too long for SES goes without their name
///   ([`without_overlong_name`]).
/// - `RateLimited('emails')`: SES allows 10 sends a second. PHP releases a job over the limit back
///   to the queue for a second; here the send waits for the next slot, which keeps the same pace
///   without spending a try. The wait is capped ([`MAX_WAIT_FOR_A_SLOT`]): a send made during a
///   request (a verification or password reset email) is never held longer than that, and PHP,
///   which limits only queued mail, never holds one at all.
#[derive(Debug, Clone)]
pub struct Guarded {
    pub mailer: String,
}

/// The `emails` limiter of `AppServiceProvider`.
const EMAILS_PER_SECOND: u32 = 10;

/// How long a send waits for the limiter before going out anyway. A slot frees every second, so
/// only a limiter both backends saturate at once ever reaches it.
const MAX_WAIT_FOR_A_SLOT: Duration = Duration::from_secs(3);

// @parity listener:App\Listeners\DropSuppressedRecipients@handle
impl Transport for Guarded {
    async fn send(&self, email: &Email) -> laravel::Result<SentMessage> {
        let mut kept = Vec::with_capacity(email.to().len());
        for recipient in email.to() {
            if !SuppressedEmailAddress::is_suppressed(recipient.email()).await? {
                kept.push(recipient.clone());
            }
        }
        if kept.is_empty() {
            return Ok(SentMessage::default());
        }

        wait_for_a_slot().await;

        let sent = mail::mailer(&self.mailer).send(resend_to(email, &kept)).await?;

        // PHP reads the message id off the `X-SES-Message-ID` header, which only its SES transport
        // writes: what any other provider calls its id never reaches the app. (PHP's `roundrobin`
        // mailer could pick SES too; this app has none, see `config::mail`.)
        Ok(if self.mailer == SES {
            sent
        } else {
            SentMessage::default()
        })
    }
}

async fn wait_for_a_slot() {
    let started = Instant::now();
    while rate_limiter::take_slot("emails", Limit::per_second(EMAILS_PER_SECOND))
        .await
        .is_err()
    {
        if started.elapsed() >= MAX_WAIT_FOR_A_SLOT {
            tracing::warn!("The emails limiter stayed full; sending anyway");
            break;
        }
        task::sleep(100.milliseconds()).await;
    }
}

/// The rendered email again, to the recipients that are left, named as SES takes them.
fn resend_to(email: &Email, to: &[Address]) -> Message {
    let named = |recipients: &[Address]| recipients.iter().map(without_overlong_name).collect::<Vec<_>>();
    let mut message = Message::new()
        .from(email.from().clone())
        .reply_to(email.reply_to().to_vec())
        .to(named(to))
        .cc(named(email.cc()))
        .bcc(named(email.bcc()))
        .subject(email.subject());
    if let Some(html) = email.html() {
        message = message.html(html.to_owned());
    }
    if let Some(text) = email.text() {
        message = message.text(text.to_owned());
    }
    for (name, value) in email.headers() {
        message = message.header(name, value);
    }
    for (name, value) in email.tags() {
        message = message.tag(name, value);
    }
    for attachment in email.attachments() {
        message = message.attach(attachment.clone());
    }
    message
}

/// The `smtp` mailer of `config/mail.php` (Mailpit in development). `MAIL_SCHEME=smtps`, or port
/// 465 without a scheme, connects over TLS; otherwise TLS starts when the server offers it.
///
/// Partial: `MAIL_URL` isn't read.
#[derive(Debug, Clone)]
pub struct Smtp {
    pub scheme: Option<String>,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub password: Option<String>,
    pub local_domain: Option<String>,
}

impl Transport for Smtp {
    async fn send(&self, email: &Email) -> laravel::Result<SentMessage> {
        let recipients = email
            .to()
            .iter()
            .chain(email.cc())
            .chain(email.bcc())
            .map(|address| address.email().parse())
            .collect::<Result<Vec<_>, _>>()?;
        let envelope = lettre::address::Envelope::new(Some(email.from().email().parse()?), recipients)?;

        let tls = TlsParameters::new(self.host.clone())?;
        let implicit_tls = self.scheme.as_deref() == Some("smtps") || (self.scheme.is_none() && self.port == 465);
        let mut transport = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&self.host)
            .port(self.port)
            .tls(if implicit_tls {
                Tls::Wrapper(tls)
            } else {
                Tls::Opportunistic(tls)
            });
        if let Some(domain) = &self.local_domain {
            transport = transport.hello_name(ClientId::Domain(domain.clone()));
        }
        if let (Some(username), Some(password)) = (&self.username, &self.password) {
            transport = transport.credentials((username.clone(), password.clone()).into());
        }

        transport.build().send_raw(&envelope, &email.to_mime().await?).await?;

        Ok(SentMessage::default())
    }
}

/// The `array` mailer: keeps nothing and sends nothing. PHP's keeps the messages for its tests;
/// Rust's tests read `mail::fake()` instead.
#[derive(Debug, Clone, Copy)]
pub struct Discard;

impl Transport for Discard {
    async fn send(&self, _email: &Email) -> laravel::Result<SentMessage> {
        Ok(SentMessage::default())
    }
}

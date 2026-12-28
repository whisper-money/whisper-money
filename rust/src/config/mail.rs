use laravel::config::mail::{Mail, MailerConfig, Ses};
use laravel::config::queue::AwsCredentials;
use laravel::config::{self, Env};
use laravel::mail::Address;

use crate::config::env_values::{EnvValues, Value};
use crate::mail::transport::{Guarded, Smtp};

/// The mailer every send goes through ([`Guarded`]), which hands the message to the one
/// `MAIL_MAILER` names. Its driver has the same name, as do the two below.
pub const GUARDED: &str = "guarded";
/// The mailers whose drivers the framework doesn't ship.
pub const SMTP: &str = "smtp";
/// The mailer `MAIL_MAILER` names unless set.
pub const SES: &str = "ses";
pub const ARRAY: &str = "array";

/// `mail.from`: the address and name every mail is sent from unless it names another.
#[must_use]
pub fn sender(env: &EnvValues) -> (String, String) {
    (
        // @parity config:mail.from.address
        env.value("MAIL_FROM_ADDRESS", "no-reply@whisper.money").to_text(),
        // @parity config:mail.from.name
        env.value("MAIL_FROM_NAME", "Whisper Money").to_text(),
    )
}

/// `config/mail.php`: its mailers by the same names (`ses`, `resend`, `smtp`, `log`, `array`,
/// `failover` over `smtp` then `log`), `ses` by default, and its sender, with `config/services.php`'s
/// SES and Resend keys, all read as PHP reads them. What PHP doesn't read is left to the framework:
/// `MAIL_QUEUE`, `MAIL_QUEUE_CONNECTION`, `MAIL_LOGO_URL`, `SES_CONFIGURATION_SET` and the SES
/// stand-in's `AWS_ENDPOINT_URL_SESV2`.
///
/// Partial: no `postmark`, `sendmail` or `roundrobin` mailer (none is used), and no `MAIL_URL`.
#[config::section]
fn mail(env: &Env) -> Mail {
    let mut mail = Mail::from_env(env);
    let env = EnvValues::new(env);

    let (address, name) = sender(&env);
    mail.from = Address::new(address).with_name(name);

    if let Some(MailerConfig::Ses(ses)) = mail.mailers.get_mut(SES) {
        configure_ses(ses, &env);
    }
    if let Some(MailerConfig::Resend(resend)) = mail.mailers.get_mut("resend") {
        resend.key = resend_key(&env);
    }

    mail.add_mailer(SMTP, MailerConfig::custom(SMTP).settings(smtp(&env)))
        .add_mailer(ARRAY, MailerConfig::custom(ARRAY))
        .add_mailer("failover", MailerConfig::failover([SMTP, "log"]))
        .add_mailer(
            GUARDED,
            MailerConfig::custom(GUARDED).settings(Guarded { mailer: delivery(&env) }),
        );
    mail.default = GUARDED.to_owned();

    mail
}

/// The mailer `MAIL_MAILER` names, `ses` unless set. A blank or null one names no mailer, so
/// sending fails as in PHP. Naming the guarded mailer itself would make every send hand the
/// message back to itself.
#[must_use]
pub fn delivery(env: &EnvValues) -> String {
    Some(env.value("MAIL_MAILER", SES).to_text())
        .filter(|mailer| mailer != GUARDED)
        .unwrap_or_else(|| SES.to_owned())
}

/// `services.resend.key`, the Resend mailer's key: empty, sending fails.
#[must_use]
pub fn resend_key(env: &EnvValues) -> String {
    env.value("RESEND_API_KEY", Value::Null).to_text()
}

/// `mail.mailers.smtp`, with what Symfony makes of falsy parts: no scheme picks `smtps` on port
/// 465, and no username (or password) means no authentication. PHP hands a port that isn't a number to Symfony, which fails to send; Rust
/// reads its leading number, and 0 fails to connect.
#[must_use]
pub fn smtp(env: &EnvValues) -> Smtp {
    Smtp {
        scheme: env.value("MAIL_SCHEME", Value::Null).to_truthy_text(),
        host: env.value("MAIL_HOST", "127.0.0.1").to_text(),
        port: env.value("MAIL_PORT", "2525").to_int_as(0, u16::MAX),
        username: env.value("MAIL_USERNAME", Value::Null).to_truthy_text(),
        password: env.value("MAIL_PASSWORD", Value::Null).to_truthy_text(),
        local_domain: match env.get("MAIL_EHLO_DOMAIN") {
            Some(domain) => domain.to_optional_text(),
            None => app_host(&env.value("APP_URL", "http://localhost").to_text()),
        },
    }
}

/// `services.ses` as `MailManager::addSesCredentials()` takes it: the key and secret only when
/// neither is empty (`''`, `'0'`), else the credentials the AWS SDK finds, and the token only
/// when it isn't empty either.
pub fn configure_ses(ses: &mut Ses, env: &EnvValues) {
    let filled = |name: &str| env.value(name, Value::Null).to_truthy_text();

    ses.region = Some(env.value("AWS_DEFAULT_REGION", "us-east-1").to_text());
    ses.credentials = filled("AWS_ACCESS_KEY_ID")
        .zip(filled("AWS_SECRET_ACCESS_KEY"))
        .map(|(key, secret)| AwsCredentials {
            key,
            secret,
            token: filled("AWS_SESSION_TOKEN"),
        });
}

/// `parse_url($url, PHP_URL_HOST)`.
fn app_host(url: &str) -> Option<String> {
    crate::support::url_parts::UrlParts::parse(url)?.host.map(str::to_owned)
}

/// `mail.drip_from`: the drip emails come from the two of us, not from the app's no-reply address.
#[derive(Clone, Debug)]
pub struct DripFrom {
    // @parity config:mail.drip_from.address
    pub address: String,
    // @parity config:mail.drip_from.name
    pub name: String,
}

impl DripFrom {
    /// `mail.drip_from`.
    #[must_use]
    pub fn from_env_values(env: &EnvValues) -> Self {
        Self {
            address: env.value("MAIL_DRIP_FROM_ADDRESS", "hi@whisper.money").to_text(),
            name: env.value("MAIL_DRIP_FROM_NAME", "Álvaro and Víctor").to_text(),
        }
    }

    /// The sender, as an address.
    #[must_use]
    pub fn address() -> Address {
        let config = laravel::config();
        let drip = config.section::<Self>();

        Address::new(drip.address.clone()).with_name(drip.name.clone())
    }
}

/// `mail.drip_emails_enabled`: the switch for every lifecycle email the scheduled commands send.
#[derive(Clone, Debug)]
pub struct DripEmails {
    // @parity config:mail.drip_emails_enabled
    pub enabled: bool,
}

impl DripEmails {
    /// `env('DRIP_EMAILS_ENABLED', true)`, read for its truth as PHP tests it.
    #[must_use]
    pub fn from_env_values(env: &EnvValues) -> Self {
        Self {
            enabled: env.value("DRIP_EMAILS_ENABLED", true).to_bool(),
        }
    }

    /// `mail.drip_emails_enabled`, with a PHP test's override when the test hooks are on.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn enabled() -> laravel::Result<bool> {
        let enabled = laravel::config().section::<Self>().enabled;

        crate::parity::config("mail.drip_emails_enabled", || enabled).await
    }
}

/// `mail.report_recipients`: who the internal owner reports go to, a comma-separated list.
#[derive(Clone, Debug)]
pub struct ReportRecipients {
    // @parity config:mail.report_recipients
    pub recipients: Vec<String>,
}

impl ReportRecipients {
    /// `REPORT_RECIPIENTS`, trimmed and without the falsy entries.
    #[must_use]
    pub fn from_env_values(env: &EnvValues) -> Self {
        Self {
            recipients: env.value("REPORT_RECIPIENTS", "").to_list(),
        }
    }

    /// The addresses, with a PHP test's override when the test hooks are on.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn all() -> laravel::Result<Vec<String>> {
        let listed = laravel::config().section::<Self>().recipients.clone();

        crate::parity::config("mail.report_recipients", || listed).await
    }
}

/// `mail.newsletter_default_sender`: who a newsletter is from unless the admin picks another.
// @parity config:mail.newsletter_default_sender
pub const DEFAULT_NEWSLETTER_SENDER: &str = "hi";

/// One identity a newsletter can be sent from: its key in `newsletters.sender`, its address and
/// name, and the key replies go to when it isn't itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewsletterSender {
    pub key: &'static str,
    pub address: String,
    pub name: String,
    pub reply_to: Option<&'static str>,
}

/// `mail.newsletter_senders`: the closed list of identities a newsletter can be sent from. Nobody
/// reads no-reply@, so replies to it land in the shared hi@ inbox.
// @parity config:mail.newsletter_senders
#[derive(Clone, Debug)]
pub struct NewsletterSenders {
    pub hi_address: String,
    pub hi_name: String,
    pub no_reply_address: String,
    pub no_reply_name: String,
    pub victor_address: String,
    pub victor_name: String,
    pub alvaro_address: String,
    pub alvaro_name: String,
}

impl NewsletterSenders {
    /// `mail.newsletter_senders`.
    #[must_use]
    pub fn from_env_values(env: &EnvValues) -> Self {
        let text = |key, default| env.value(key, default).to_text();

        Self {
            hi_address: text("MAIL_NEWSLETTER_HI_ADDRESS", "hi@whisper.money"),
            hi_name: text("MAIL_NEWSLETTER_HI_NAME", "Álvaro y Víctor"),
            no_reply_address: text("MAIL_NEWSLETTER_NO_REPLY_ADDRESS", "no-reply@whisper.money"),
            no_reply_name: text("MAIL_NEWSLETTER_NO_REPLY_NAME", "Whisper Money"),
            victor_address: text("MAIL_NEWSLETTER_VICTOR_ADDRESS", "victor@whisper.money"),
            victor_name: text("MAIL_NEWSLETTER_VICTOR_NAME", "Víctor de Whisper Money"),
            alvaro_address: text("MAIL_NEWSLETTER_ALVARO_ADDRESS", "alvaro@whisper.money"),
            alvaro_name: text("MAIL_NEWSLETTER_ALVARO_NAME", "Álvaro de Whisper Money"),
        }
    }

    /// The senders, in the order the admin sees them.
    #[must_use]
    pub fn all() -> Vec<NewsletterSender> {
        let config = laravel::config();
        let senders = config.section::<Self>();
        let sender = |key, address: &String, name: &String, reply_to| NewsletterSender {
            key,
            address: address.clone(),
            name: name.clone(),
            reply_to,
        };

        vec![
            sender(DEFAULT_NEWSLETTER_SENDER, &senders.hi_address, &senders.hi_name, None),
            sender(
                "no_reply",
                &senders.no_reply_address,
                &senders.no_reply_name,
                Some(DEFAULT_NEWSLETTER_SENDER),
            ),
            sender("victor", &senders.victor_address, &senders.victor_name, None),
            sender("alvaro", &senders.alvaro_address, &senders.alvaro_name, None),
        ]
    }

    /// The keys `newsletters.sender` may hold (`Newsletter::senderKeys()`).
    #[must_use]
    pub fn keys() -> Vec<&'static str> {
        Self::all().into_iter().map(|sender| sender.key).collect()
    }

    /// The sender `key` names; the default one for a key no longer listed, so an old newsletter
    /// still renders.
    #[must_use]
    pub fn find(key: &str) -> NewsletterSender {
        let all = Self::all();
        let at = all
            .iter()
            .position(|sender| sender.key == key)
            .or_else(|| all.iter().position(|sender| sender.key == DEFAULT_NEWSLETTER_SENDER))
            .expect("the default sender is listed");

        all.into_iter().nth(at).expect("a listed sender")
    }
}

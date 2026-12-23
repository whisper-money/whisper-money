use laravel::config::mail::{Mail, MailerConfig};
use laravel::config::{self, Env, Section};
use laravel::mail::Address;

use crate::config::php_env::PhpEnv;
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
pub fn sender(env: &PhpEnv) -> (String, String) {
    (
        // @parity config:mail.from.address
        env.value("MAIL_FROM_ADDRESS", "no-reply@whisper.money").to_text(),
        // @parity config:mail.from.name
        env.value("MAIL_FROM_NAME", "Whisper Money").to_text(),
    )
}

/// `config/mail.php`: its mailers by the same names (`ses`, `resend`, `smtp`, `log`, `array`,
/// `failover` over `smtp` then `log`), `ses` by default, and its sender.
///
/// Partial: no `postmark`, `sendmail` or `roundrobin` mailer (none is used).
#[config::section]
fn mail(env: &Env) -> Mail {
    let mut mail = Mail::from_env(env);

    let (address, name) = sender(&PhpEnv::new(env));
    mail.from = Address::new(address).with_name(name);

    // `MAIL_MAILER` as `config/mail.php` reads it, `ses` unless set. Naming the guarded mailer
    // itself would make every send hand the message back to itself.
    let delivery = env
        .get::<String>("MAIL_MAILER")
        .filter(|mailer| mailer != GUARDED)
        .unwrap_or_else(|| SES.to_owned());

    mail.add_mailer(
        SMTP,
        MailerConfig::custom(SMTP).settings(Smtp {
            scheme: env.get("MAIL_SCHEME"),
            host: env.get("MAIL_HOST").unwrap_or_else(|| "127.0.0.1".to_owned()),
            port: env.get("MAIL_PORT").unwrap_or(2525),
            username: env.get("MAIL_USERNAME"),
            password: env.get("MAIL_PASSWORD"),
            local_domain: env.get("MAIL_EHLO_DOMAIN").or_else(|| app_host(env)),
        }),
    )
    .add_mailer(ARRAY, MailerConfig::custom(ARRAY))
    .add_mailer("failover", MailerConfig::failover([SMTP, "log"]))
    .add_mailer(
        GUARDED,
        MailerConfig::custom(GUARDED).settings(Guarded { mailer: delivery }),
    );
    mail.default = GUARDED.to_owned();

    mail
}

/// `parse_url(APP_URL, PHP_URL_HOST)`.
fn app_host(env: &Env) -> Option<String> {
    let url = env
        .get::<String>("APP_URL")
        .unwrap_or_else(|| "http://localhost".to_owned());
    let rest = url.split_once("://").map_or(url.as_str(), |(_, rest)| rest);
    let host = rest.split(['/', ':', '?', '#']).next()?;

    (!host.is_empty()).then(|| host.to_owned())
}

/// `mail.drip_from`: the drip emails come from the two of us, not from the app's no-reply address.
#[derive(Clone, Debug, Section)]
pub struct DripFrom {
    // @parity config:mail.drip_from.address
    pub address: String,
    // @parity config:mail.drip_from.name
    pub name: String,
}

impl DripFrom {
    /// `mail.drip_from`.
    #[must_use]
    pub fn from_php_env(env: &PhpEnv) -> Self {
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
#[derive(Clone, Debug, Section)]
pub struct DripEmails {
    // @parity config:mail.drip_emails_enabled
    pub enabled: bool,
}

impl DripEmails {
    /// `env('DRIP_EMAILS_ENABLED', true)`, read for its truth as PHP tests it.
    #[must_use]
    pub fn from_php_env(env: &PhpEnv) -> Self {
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
#[derive(Clone, Debug, Section)]
pub struct ReportRecipients {
    // @parity config:mail.report_recipients
    pub recipients: Vec<String>,
}

impl ReportRecipients {
    /// `REPORT_RECIPIENTS`, trimmed and without the falsy entries.
    #[must_use]
    pub fn from_php_env(env: &PhpEnv) -> Self {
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
#[derive(Clone, Debug, Section)]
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
    pub fn from_php_env(env: &PhpEnv) -> Self {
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

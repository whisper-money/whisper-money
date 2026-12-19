use laravel::config::mail::{Mail, MailerConfig};
use laravel::config::{self, Env, Section};
use laravel::mail::Address;

use crate::mail::transport::{Guarded, Smtp};

/// The mailer every send goes through ([`Guarded`]), which hands the message to the one
/// `MAIL_MAILER` names. Its driver has the same name, as do the two below.
pub const GUARDED: &str = "guarded";
/// The mailers whose drivers the framework doesn't ship.
pub const SMTP: &str = "smtp";
pub const ARRAY: &str = "array";

/// `config/mail.php`: its mailers by the same names (`ses`, `resend`, `smtp`, `log`, `array`,
/// `failover` over `smtp` then `log`), `ses` by default, and its sender.
///
/// Partial: no `postmark`, `sendmail` or `roundrobin` mailer (none is used), and the drip and
/// newsletter senders come with the mails that use them.
#[config::section]
fn mail(env: &Env) -> Mail {
    let mut mail = Mail::from_env(env);

    // @parity config:mail.from.address
    let address = env
        .get("MAIL_FROM_ADDRESS")
        .unwrap_or_else(|| "no-reply@whisper.money".to_owned());
    // @parity config:mail.from.name
    let name = env.get("MAIL_FROM_NAME").unwrap_or_else(|| "Whisper Money".to_owned());
    mail.from = Address::new(address).with_name(name);

    // `MAIL_MAILER` as `config/mail.php` reads it, `ses` unless set. Naming the guarded mailer
    // itself would make every send hand the message back to itself.
    let delivery = env
        .get::<String>("MAIL_MAILER")
        .filter(|mailer| mailer != GUARDED)
        .unwrap_or_else(|| "ses".to_owned());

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
    #[env("MAIL_DRIP_FROM_ADDRESS", default = "hi@whisper.money")]
    pub address: String,
    // @parity config:mail.drip_from.name
    #[env("MAIL_DRIP_FROM_NAME", default = "Álvaro and Víctor")]
    pub name: String,
}

impl DripFrom {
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
    #[env("DRIP_EMAILS_ENABLED", default = true)]
    pub enabled: bool,
}

impl DripEmails {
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
    #[env("REPORT_RECIPIENTS", default = "")]
    pub recipients: String,
}

impl ReportRecipients {
    /// The addresses, trimmed and without empty entries, with a PHP test's override when the test
    /// hooks are on.
    ///
    /// # Errors
    ///
    /// Fails when an override doesn't deserialize.
    pub async fn all() -> laravel::Result<Vec<String>> {
        let listed: Vec<String> = laravel::config()
            .section::<Self>()
            .recipients
            .split(',')
            .map(str::trim)
            .filter(|recipient| !recipient.is_empty())
            .map(str::to_owned)
            .collect();

        crate::parity::config("mail.report_recipients", || listed).await
    }
}

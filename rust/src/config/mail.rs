use laravel::config::mail::{Mail, MailerConfig};
use laravel::config::{self, Env};
use laravel::mail::Address;

use crate::mail::transport::Smtp;

/// The mailer every send goes through ([`crate::mail::transport::Guarded`]), which hands the
/// message to the one `MAIL_MAILER` names.
pub const GUARDED: &str = "guarded";
/// The drivers the framework doesn't ship.
pub const SMTP_DRIVER: &str = "smtp";
pub const DISCARD_DRIVER: &str = "array";
pub const GUARDED_DRIVER: &str = "guarded";

/// `MAIL_MAILER` as `config/mail.php` reads it, `ses` unless set.
#[derive(Debug, Clone)]
pub struct DeliveryMailer(pub String);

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

    mail.add_mailer(
        "smtp",
        MailerConfig::custom(SMTP_DRIVER).settings(Smtp {
            scheme: env.get("MAIL_SCHEME"),
            host: env.get("MAIL_HOST").unwrap_or_else(|| "127.0.0.1".to_owned()),
            port: env.get("MAIL_PORT").unwrap_or(2525),
            username: env.get("MAIL_USERNAME"),
            password: env.get("MAIL_PASSWORD"),
            local_domain: env.get("MAIL_EHLO_DOMAIN").or_else(|| app_host(env)),
        }),
    )
    .add_mailer("array", MailerConfig::custom(DISCARD_DRIVER))
    .add_mailer("failover", MailerConfig::failover(["smtp", "log"]))
    .add_mailer(
        GUARDED,
        MailerConfig::custom(GUARDED_DRIVER).settings(DeliveryMailer(
            env.get("MAIL_MAILER").unwrap_or_else(|| "ses".to_owned()),
        )),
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

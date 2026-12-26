//! `App\Actions\Fortify\CreateNewUser`: the sign-up form's rules, and the language, region,
//! currency, timezone and price a new user starts with.

use laravel::hash::Password;
use laravel::model::create;

use crate::config::registration::Registration;
use crate::config::subscriptions::Subscriptions;
use crate::models::User;
use crate::{currencies, locale, pricing};

/// The format locale browsers send by default, too common to tell where someone lives.
const OS_DEFAULT_FORMAT_LOCALE: &str = "en-US";

/// The sign-up form, as `CreateNewUser` validates it. Fortify lowercases the email first.
#[laravel::input]
#[validate(anyone)]
pub struct NewUser {
    #[validate(required, max_length(255))]
    pub name: String,
    #[transform(lowercase)]
    #[validate(required, email, max_length(255), unique(User::email))]
    pub email: String,
    #[validate(required, password, confirmed)]
    pub password: Password,
    #[validate(max_length(255))]
    pub timezone: Option<String>,
    #[validate(max_length(255))]
    pub signup_plan: Option<String>,
    #[serde(default)]
    pub remember: bool,
}

/// Creates the user the form describes, already verified while email verification is off. `accept_language` is the request's header: it decides the
/// language, and the region amounts are written in, and with the timezone the currency and price.
///
/// # Errors
///
/// Fails when a setting or the database can't be read or written.
pub async fn create_new_user(form: &NewUser, accept_language: Option<&str>) -> laravel::Result<User> {
    let signup_plan = signup_plan(form.signup_plan.as_deref());
    let language = locale::language_from_header(accept_language);
    let requested_format_locale = locale::requested_format_locale(accept_language);
    let format_locale = requested_format_locale.unwrap_or_else(|| locale::fallback_format_locale(Some(language)));
    let timezone = form
        .timezone
        .as_deref()
        .filter(|timezone| crate::support::timezone::is_identifier(timezone));
    let currency = infer_currency(requested_format_locale, format_locale, timezone);
    let price_arm = price_arm(timezone, currency).await?;
    let paywall_seen_at = (signup_plan == Some("free")).then(|| laravel::now().timestamp());
    let email_verified_at = (!Registration::current().await?.verifies_email).then(|| laravel::now().timestamp());

    create!(User {
        name: &form.name,
        email: &form.email,
        password: &form.password,
        locale: language,
        format_locale: format_locale,
        currency_code: currency,
        timezone: timezone,
        signup_plan: signup_plan,
        paywall_seen_at: paywall_seen_at,
        price_arm: price_arm,
        email_verified_at: email_verified_at,
    })
    .await
}

/// Which landing pricing card the user came from: `SignupPlan::fromRequest()`.
// @parity enum:App\Enums\SignupPlan
pub fn signup_plan(value: Option<&str>) -> Option<&'static str> {
    match value {
        Some("free") => Some("free"),
        Some("paid") => Some("paid"),
        _ => None,
    }
}

/// A region the browser asked for wins, except the OS default `en-US`; then the timezone's
/// country; then whatever the language fallback guessed.
fn infer_currency(requested_format_locale: Option<&str>, format_locale: &str, timezone: Option<&str>) -> &'static str {
    requested_format_locale
        .filter(|requested| *requested != OS_DEFAULT_FORMAT_LOCALE)
        .and_then(|requested| currencies::for_region(requested.get(requested.len().saturating_sub(2)..)?))
        .or_else(|| currencies::for_timezone(timezone))
        .unwrap_or_else(|| currencies::for_format_locale(format_locale))
}

/// The regional price, fixed at sign-up for good: `latam` for someone from Latin America while
/// that price is offered.
async fn price_arm(timezone: Option<&str>, currency: &str) -> laravel::Result<Option<&'static str>> {
    let offered = Subscriptions::current().await?.latam_pricing;

    Ok((offered && pricing::is_latam(timezone, currency)).then_some(pricing::LATAM_TIER))
}

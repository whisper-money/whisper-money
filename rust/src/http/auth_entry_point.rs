//! Where signing in and out leads: `App\Services\AuthEntryPointService` and Fortify's redirects
//! (`config/fortify.php`'s `home`).

use laravel::cookie::Cookie;
use laravel::inertia;
use laravel::prelude::*;
use laravel::session::Session;
use laravel::url;

use crate::config::registration::Registration;

/// The cookie that marks a browser someone signed in on, so its next visit gets the login form
/// rather than the sign-up one.
pub const RETURNING_USER_COOKIE: &str = "whisper_money_returning_user";

/// Fortify's `home`: where a sign-in goes when nothing was intended.
pub const HOME: &str = "/dashboard";

/// The session key `Authenticate` keeps the page a guest was turned away from under, as Laravel's
/// `redirect()->guest()` does.
pub const INTENDED: &str = "url.intended";

/// The session keys a login waiting on its second factor keeps the user's ID and "remember me"
/// under, for the two-factor challenge, as Fortify does.
pub const LOGIN_ID: &str = "login.id";
pub const LOGIN_REMEMBER: &str = "login.remember";

/// The campaign parameters PostHog reads off the URL a page loads on. A parameter that isn't a
/// single value is dropped.
#[laravel::query]
struct CampaignParameters {
    utm_source: Option<String>,
    utm_medium: Option<String>,
    utm_campaign: Option<String>,
    utm_content: Option<String>,
    utm_term: Option<String>,
}

/// Routes that end in a redirect to another domain: the OAuth client once an authorization is
/// granted (`passport.authorizations.authorize`), and Stripe's billing portal
/// (`settings.billing.portal`).
const OFF_SITE_DESTINATIONS: &[&str] = &["/oauth/authorize", "/settings/billing/portal"];

/// Pages (so read with a `GET`) whose guests are sent to the login form even on a first visit: an OAuth authorization,
/// an emailed import link and the billing links of the failed-payment emails, which only an existing
/// account is ever sent (`passport.authorizations.authorize`, `onboarding.import-link.show`,
/// `settings.billing`, `settings.billing.portal`).
const LOGIN_FIRST_PATHS: &[&str] = &[
    "oauth/authorize",
    "onboarding/import-link/*",
    "settings/billing",
    "settings/billing/portal",
];

/// Five years, as the PHP app sets it; browsers cap it at 400 days.
const RETURNING_USER_COOKIE_DAYS: i64 = 365 * 5;

/// Where a guest turned away from `request` goes: the login form for a browser someone signed in on
/// before, or the sign-up form, with the campaign parameters of the link they followed:
/// `AuthEntryPointService::guestRedirectRoute()`.
///
/// # Errors
///
/// Fails when the registration settings can't be read.
pub async fn guest_redirect(request: &Request) -> laravel::Result<String> {
    let login_first = has_signed_in_before(request)
        || !Registration::current().await?.enabled
        || (request.method().is_safe() && LOGIN_FIRST_PATHS.iter().any(|path| request.resembles(path)));
    let page = if login_first { "/login" } else { "/register" };

    let campaign: CampaignParameters = request.query().await?;

    Ok(campaign.appended_to(&url::to(page)))
}

/// Sends a user who just signed in to where they were heading, or [`HOME`]. Inertia can't follow
/// a destination that leaves the app, so that one is reached with a full page visit:
/// `AuthEntryPointService::redirectToIntended()`.
///
/// # Errors
///
/// Fails when the request has no Inertia context for a destination that leaves the app.
pub fn redirect_to_intended(session: &Session) -> laravel::Result<Response> {
    redirect_to_intended_or(session, HOME)
}

/// [`redirect_to_intended`], to `fallback` (a path) when nothing was intended: Laravel's
/// `redirect()->intended($fallback)`.
///
/// # Errors
///
/// Fails when the request has no Inertia context for a destination that leaves the app.
pub fn redirect_to_intended_or(session: &Session, fallback: &str) -> laravel::Result<Response> {
    let target = session.pull::<String>(INTENDED).unwrap_or_else(|| url::to(fallback));
    let leaves_the_app = OFF_SITE_DESTINATIONS
        .iter()
        .any(|path| target.starts_with(&url::to(path)));

    if leaves_the_app {
        return Ok(inertia::location(&target)?.into_response());
    }

    Ok(Redirect::to(target).into_response())
}

/// `AuthEntryPointService::queueReturningUserCookie()`'s cookie. It takes the session cookie's
/// domain, `Secure` and `SameSite` and is `HttpOnly`, as the PHP one is.
// @parity config:session.domain
// @parity config:session.secure
// @parity config:session.same_site
pub fn returning_user_cookie() -> Cookie {
    Cookie::new(RETURNING_USER_COOKIE, "1").max_age(RETURNING_USER_COOKIE_DAYS.days())
}

/// PHP's `filter_var($cookie, FILTER_VALIDATE_BOOL)`.
fn has_signed_in_before(request: &Request) -> bool {
    request
        .cookie(RETURNING_USER_COOKIE)
        .is_some_and(|value| matches!(value.trim().to_lowercase().as_str(), "1" | "true" | "on" | "yes"))
}

impl CampaignParameters {
    /// `base` with the parameters that hold a value, encoded as PHP's `http_build_query()` does.
    fn appended_to(self, base: &str) -> String {
        let query: Vec<String> = [
            ("utm_source", self.utm_source),
            ("utm_medium", self.utm_medium),
            ("utm_campaign", self.utm_campaign),
            ("utm_content", self.utm_content),
            ("utm_term", self.utm_term),
        ]
        .into_iter()
        .filter_map(|(name, value)| {
            Some(format!(
                "{name}={}",
                url_encode(&value.filter(|value| !value.is_empty())?)
            ))
        })
        .collect();

        if query.is_empty() {
            return base.to_owned();
        }

        format!("{base}?{}", query.join("&"))
    }
}

/// PHP's `urlencode()`.
fn url_encode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' => char::from(byte).to_string(),
            b' ' => "+".to_owned(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

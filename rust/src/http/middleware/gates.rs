//! The gates in front of the app's own pages: the onboarding (`onboarded`), the paywall
//! (`subscribed`), the admin panel (`admin`) and the flags behind which some pages wait.

use laravel::http::header::{CONTENT_SECURITY_POLICY, HeaderValue, X_FRAME_OPTIONS};
use laravel::http::{Next, middleware};
use laravel::inertia;
use laravel::prelude::*;

use crate::config::accounts::Accounts;
use crate::config::subscriptions::Subscriptions;
use crate::enums::IntegrationRequestStatus;
use crate::features;
use crate::http::current_user;
use crate::models::{IntegrationRequest, Subscription};

/// Sends a user who hasn't finished the onboarding to it, and one who has away from it. The
/// open-banking routes stay open during the onboarding, so a bank can be connected from it.
///
/// The routes that stay open are told apart by their path.
#[middleware]
pub async fn ensure_onboarding_complete(request: Request, next: Next) -> laravel::Result<Response> {
    let Some(user) = current_user(&request).await? else {
        return Ok(next.run(request).await);
    };

    let path = request.path();
    let is_onboarding_route = path == "/onboarding" || path.starts_with("/onboarding/");

    if user.is_onboarded() {
        // The emailed import link is asked for from the dashboard too, by a user whose only
        // movements are the onboarding estimates. The link itself (`/onboarding/import-link/*`) has
        // to stay outside this group, or an onboarded user would be sent away from it.
        if is_onboarding_route && path != "/onboarding/import-link" {
            return Ok(Redirect::to(laravel::url::to("/dashboard")).into_response());
        }

        return Ok(next.run(request).await);
    }

    if is_onboarding_route || path.starts_with("/open-banking/") {
        return Ok(next.run(request).await);
    }

    Ok(Redirect::to(laravel::url::to("/onboarding")).into_response())
}

/// Keeps the paid pages behind the paywall. A plan lets the user through, a paused one never does,
/// and without one the free plan does once the user has seen the paywall (or has nothing to pay for
/// yet) and holds nothing the plan gates.
#[middleware]
pub async fn ensure_user_is_subscribed(request: Request, next: Next) -> laravel::Result<Response> {
    if !Subscriptions::current().await?.enabled {
        return Ok(next.run(request).await);
    }

    let Some(user) = current_user(&request).await? else {
        return Ok(to_paywall());
    };

    // The paid plan and a paused subscription, reading the subscription once.
    let subscription = user.default_subscription().await?.filter(Subscription::is_valid);
    if subscription
        .as_ref()
        .is_some_and(|subscription| !subscription.is_paused())
    {
        return Ok(next.run(request).await);
    }

    if subscription.is_some() || user.has_paid_features_to_give_up().await? {
        return Ok(to_paywall());
    }

    // Without a single transaction there is nothing yet for the plan to do, so the paywall waits
    // until the first ones land.
    if !user.has_seen_paywall() && !user.has_nothing_to_pay_for_yet().await? {
        return Ok(to_paywall());
    }

    Ok(next.run(request).await)
}

/// Lets only the `ADMIN_EMAIL` accounts into the admin panel. Anyone else gets a 404 rather than a
/// 403, so `/admin` does not advertise itself.
///
/// Every admin page's navigation shows how many integration requests wait for review. It is
/// shared here, behind the check, so no other request counts them; lazily, so a partial reload
/// that doesn't ask for it skips the count too.
#[middleware]
pub async fn ensure_user_is_admin(request: Request, next: Next) -> laravel::Result<Response> {
    let accounts = Accounts::current().await?;
    let is_admin = current_user(&request)
        .await?
        .is_some_and(|user| user.is_admin(&accounts));
    if !is_admin {
        return Err(laravel::abort(404));
    }

    inertia::share(
        "pendingIntegrationRequestCount",
        inertia::lazy(async || {
            IntegrationRequest::query()
                .filter(IntegrationRequest::status.eq(IntegrationRequestStatus::Pending))
                .count()
                .await
        }),
    )?;

    Ok(next.run(request).await)
}

pub(crate) fn to_paywall() -> Response {
    Redirect::to(laravel::url::to("/subscribe")).into_response()
}

/// Forbids every origin from framing the response, so a page whose buttons grant access or that
/// shows a secret can't be overlaid and clicked through from another site. The framework's
/// `SecurityHeaders` keeps the `X-Frame-Options` set here.
#[middleware]
pub async fn deny_framing(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("frame-ancestors 'none'"),
    );

    response
}

/// The routes only Enable Banking can serve are a 404 on an install without its credentials, since
/// there the endpoint genuinely does not exist.
#[middleware]
pub async fn ensure_open_banking_configured(request: Request, next: Next) -> laravel::Result<Response> {
    if !crate::config::services::Services::current().await?.open_banking_enabled {
        return Err(laravel::abort(404));
    }

    Ok(next.run(request).await)
}

/// The forecast's routes are a 404 without the flag.
#[middleware]
pub async fn ensure_forecast_is_active(request: Request, next: Next) -> laravel::Result<Response> {
    match current_user(&request).await? {
        Some(user) if user.features().active(features::forecast).await? => Ok(next.run(request).await),
        _ => Err(laravel::abort(404)),
    }
}

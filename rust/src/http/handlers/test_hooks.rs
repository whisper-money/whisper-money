//! The `/_test/*` routes the PHP parity driver calls. `rust/README.md` documents the contract.

use laravel::auth::Auth;
use laravel::container::Inject;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::models::User;
use crate::test_hooks::TestClock;

/// The application's time, and the user the session is logged in as, if any.
pub async fn health(auth: Auth<User>) -> laravel::Result<Json<Value>> {
    Ok(Json(json!({
        "status": "ok",
        "now": now(),
        "user_id": auth.id().await?,
    })))
}

/// Anyone may call the hooks: they only exist in builds with the `test-hooks` feature.
#[laravel::input]
#[validate(anyone)]
pub struct LoginAs {
    #[validate(required)]
    user_id: Uuid,
}

pub async fn login_as(auth: Auth<User>, Valid(input): Valid<LoginAs>) -> laravel::Result<Response> {
    let Some(user) = User::find(input.user_id).await? else {
        let message = format!("No user with ID {}.", input.user_id);

        return Ok((StatusCode::NOT_FOUND, Json(json!({ "message": message }))).into_response());
    };

    auth.login(&user).await?;

    Ok(Json(json!({ "user_id": user.id })).into_response())
}

#[laravel::input]
#[validate(anyone)]
pub struct TravelTo {
    now: Option<Timestamp>,
}

/// Stops the application's clock at `now`, or lets it run again when `now` is `null`.
pub async fn clock(clock: Inject<TestClock>, Valid(input): Valid<TravelTo>) -> Json<Value> {
    let application = clock.application();

    match input.now {
        Some(now) => application.travel_to(now),
        None => application.travel_back(),
    };

    Json(json!({ "now": now(), "frozen": input.now.is_some() }))
}

/// The application's time as Carbon's `toIso8601String()` writes it, with microseconds: PHP's
/// `DateTime` reads no more than six fractional digits.
fn now() -> String {
    laravel::now().strftime("%Y-%m-%dT%H:%M:%S%.6f%:z").to_string()
}

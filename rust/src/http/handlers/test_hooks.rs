//! The `/_test/*` routes the PHP parity driver calls. `rust/README.md` documents the contract.

use std::collections::BTreeMap;

use laravel::auth::Auth;
use laravel::container::Inject;
use laravel::http::client;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::{cache, mail, notification};
use serde_json::{Value, json};

use crate::models::User;
use crate::test_hooks::probe::{ProbeEvent, ProbeJob, ProbeMail, ProbeNotification};
use crate::test_hooks::{Kind, TestClock, TestState, captured, outbound};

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

/// Starts a test from a clean slate: the clock runs, the cache and rate limiter are empty, no fake
/// or HTTP stub is on, and no config is overridden. Also names the health check's path: it answers
/// before any middleware, so its responses can't carry the `x-parity-route` header.
pub async fn reset(clock: Inject<TestClock>, state: Inject<TestState>) -> laravel::Result<Json<Value>> {
    clock.application().travel_back();
    cache::flush().await?;
    state.clear();

    Ok(Json(json!({ "now": now(), "health_check": crate::HEALTH_CHECK })))
}

/// Overrides PHP config keys, given as a flat `{ "app.name": "…" }` object, for the rest of the
/// test. Only the keys the Rust code reads apply; the others are reported, and logged, as ignored.
pub async fn config(state: Inject<TestState>, request: Request) -> laravel::Result<Json<Value>> {
    let values: BTreeMap<String, Value> = request.json()?;
    let change = state.set_config(values);

    if !change.ignored.is_empty() {
        eprintln!(
            "/_test/config ignored keys the Rust code doesn't read: {}",
            change.ignored.join(", ")
        );
    }

    Ok(Json(json!(change)))
}

#[laravel::input]
#[validate(anyone)]
pub struct Fake {
    #[validate(required)]
    kinds: Vec<Kind>,
}

/// Records what the application sends, of these kinds, instead of sending it.
pub async fn fake(state: Inject<TestState>, Valid(input): Valid<Fake>) -> Json<Value> {
    state.fake(&input.kinds);

    Json(json!({ "kinds": input.kinds }))
}

/// What the fake of a kind recorded since the test turned it on.
pub async fn captured(state: Inject<TestState>, Params(name): Params<String>) -> laravel::Result<Response> {
    let Ok(kind) = name.parse::<Kind>() else {
        return Ok(laravel::abort(404).into_response());
    };

    let Some(captured) = captured::captured(&state.fakes(), kind) else {
        let message = format!("Nothing records {name}: call /_test/fake first.");

        return Ok((StatusCode::CONFLICT, Json(json!({ "message": message }))).into_response());
    };

    Ok(Json(captured).into_response())
}

/// Answers the application's outbound HTTP with these stubs from now on, in place of earlier ones.
pub async fn http_stubs(state: Inject<TestState>, request: Request) -> laravel::Result<Json<Value>> {
    let body: Value = request.json()?;
    let stubs: outbound::Stubs = serde_json::from_value(body)?;
    let count = stubs.len();
    state.stub_http(stubs.fake());

    Ok(Json(json!({ "stubs": count })))
}

/// The outbound requests the stubs answered, oldest first.
pub async fn http_requests(state: Inject<TestState>) -> Json<Value> {
    let fakes = state.fakes();
    let mut requests = fakes.earlier_requests.clone();
    requests.extend(fakes.http.as_ref().map(outbound::requests).unwrap_or_default());

    Json(json!(requests))
}

#[laravel::input]
#[validate(anyone)]
pub struct Probe {
    url: Option<String>,
}

/// Sends one of everything the hooks record (an email, a job, an event, a notification to the
/// logged-in user, and a `GET` to `url` when given), so the driver's tests can check them end to end.
pub async fn probe(auth: Auth<User>, Valid(input): Valid<Probe>) -> laravel::Result<Json<Value>> {
    mail::to("probe@example.com").send(ProbeMail { number: 42 }).await?;
    ProbeJob { number: 42 }.dispatch().await?;
    ProbeEvent { number: 42 }.dispatch().await?;

    if let Some(user) = auth.user().await? {
        notification::to(&user).send(ProbeNotification { number: 42 }).await?;
    }

    let outbound = match input.url {
        Some(url) => {
            let response = client::get(url).await?;
            json!({ "status": response.status().as_u16(), "body": response.text() })
        }
        None => Value::Null,
    };

    Ok(Json(json!({ "outbound": outbound })))
}

/// The application's time as Carbon's `toIso8601String()` writes it, with microseconds: PHP's
/// `DateTime` reads no more than six fractional digits.
fn now() -> String {
    laravel::now().strftime("%Y-%m-%dT%H:%M:%S%.6f%:z").to_string()
}

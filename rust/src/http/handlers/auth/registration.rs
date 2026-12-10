//! Signing up: Fortify's `RegisteredUserController`, with the PHP app's register view and
//! `RegisterResponse`.

use laravel::auth::Auth;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use serde_json::Value;

use crate::actions::create_new_user::{NewUser, create_new_user, signup_plan};
use crate::config::registration::Registration;
use crate::events::Registered;
use crate::http::auth_entry_point::returning_user_cookie;
use crate::models::User;

/// Which landing pricing card sent the visitor here.
#[laravel::query]
pub struct SignupLink {
    plan: Option<Value>,
}

// @parity route:GET /register
// @parity inertia:auth/register
pub async fn create(Query(link): Query<SignupLink>) -> laravel::Result<Page> {
    ensure_registration_is_enabled().await?;

    let plan = signup_plan(link.plan.as_ref().and_then(Value::as_str));

    Ok(inertia::render("auth/register", props! { "signupPlan" => plan }))
}

/// Creates the user, signs them in and sends them to onboarding.
///
/// Partial: a listener of `Registered` isn't ported yet (see [`Registered`]), so a new user gets
/// no drip emails. The verification email is sent and the default categories are created.
// @parity route:POST /register partial
pub async fn store(auth: Auth<User>, request: Request) -> laravel::Result<Response> {
    ensure_registration_is_enabled().await?;

    let form: NewUser = request.validate().await?;
    let user = create_new_user(&form, request.header("accept-language")).await?;

    Registered { user: user.clone() }.dispatch().await?;
    super::log_in(&auth, user, form.remember).await?;

    let response = if request.wants_json() {
        (StatusCode::CREATED, Json(Value::from(""))).into_response()
    } else {
        Redirect::to(laravel::url::to("/onboarding")).into_response()
    };

    Ok(response.with_cookie(returning_user_cookie()))
}

async fn ensure_registration_is_enabled() -> laravel::Result<()> {
    if Registration::current().await?.enabled {
        return Ok(());
    }

    Err(laravel::abort(403))
}

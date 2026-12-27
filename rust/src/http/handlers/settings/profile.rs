//! `App\Http\Controllers\Settings\ProfileController`: the account page, saving the profile and
//! deleting the account, with the delete-account page of `routes/settings.php`.

use laravel::auth::Auth;
use laravel::hash::Password;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::session::Session;
use laravel::time::Timestamp;
use laravel::validation::{InvalidInput, Rule, Rules, Sometimes, ValidRequest, ValidatesRequest};

use crate::actions::subscriptions;
use crate::currencies;
use crate::http::handlers::translate;
use crate::http::redirects::back;
use crate::http::session_users::CurrentPassword;
use crate::locale::{FORMAT_LOCALES, LANGUAGES};
use crate::models::User;
use crate::services::oauth::transient_token;

/// `ProfileUpdateRequest`. Changing the e-mail address, which is the login, takes the current
/// password too (`ConfirmsCurrentPassword`); the rest of the profile saves without it.
// @parity form-request:App\Http\Requests\Settings\ProfileUpdateRequest
#[laravel::input(fills = User)]
pub struct ProfileUpdate {
    #[validate(required, max_length(255))]
    name: String,
    #[validate(required, lowercase, email, max_length(255), unique(User::email, ignore = user))]
    email: String,
    #[validate(required, max_length(3))]
    currency_code: String,
    locale: Sometimes<Option<String>>,
    format_locale: Sometimes<Option<String>>,
    #[fill(skip)]
    #[allow(dead_code)]
    password: Option<Password>,
}

impl ValidatesRequest for ProfileUpdate {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        let user: User = request.user().await?.or_abort(401)?;
        let rules = rules
            .field("currency_code", [Rule::one_of(currencies::primary_codes())])
            .field("locale", [Rule::one_of(LANGUAGES.iter().copied())])
            .field("format_locale", [Rule::one_of(FORMAT_LOCALES.iter().copied())]);
        if self.email == user.email {
            return Ok(rules);
        }

        Ok(rules.field("password", [Rule::required(), CurrentPassword::of(request).await?]))
    }
}

/// The password that confirms the account's deletion.
#[laravel::input]
pub struct Deletion {
    #[validate(required)]
    #[allow(dead_code)]
    password: Password,
}

impl ValidatesRequest for Deletion {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(rules.field("password", [CurrentPassword::of(request).await?]))
    }
}

/// `mustVerifyEmail` and `requiresConfirmation` are constants in PHP too, as the app configures it:
/// `User` implements `MustVerifyEmail`, and two-factor runs with its `confirm` option on.
// @parity route:GET /settings/account
// @parity inertia:settings/account
pub async fn account(Authenticated(user): Authenticated<User>, session: Session) -> Page {
    inertia::render(
        "settings/account",
        props! {
            "mustVerifyEmail" => true,
            "status" => session.get::<String>("status"),
            "twoFactorEnabled" => user.has_enabled_two_factor_authentication(),
            "requiresConfirmation" => true,
        },
    )
}

/// The old profile page: the account page under its own URL.
// @parity route:GET /settings/profile
pub async fn edit(user: Authenticated<User>, session: Session) -> Page {
    account(user, session).await
}

/// Saves the profile. A new e-mail address has to be verified again.
// @parity route:PATCH /settings/profile
pub async fn update(
    Authenticated(mut user): Authenticated<User>,
    input: ValidRequest<ProfileUpdate>,
) -> laravel::Result<Redirect> {
    let (form, _) = input.into_parts();
    let changes_email = form.email != user.email;

    let mut update = user.update().fill(&form);
    if changes_email {
        update = update.email_verified_at(None::<Timestamp>);
    }
    update.await?;

    Ok(Redirect::to(laravel::url::to("/settings/account")))
}

/// Deletes the account and signs the user out. A trial or a paid-up plan has to be cancelled by
/// the user first; an unpaid subscription is cancelled here, with it.
// @parity route:DELETE /settings/profile
pub async fn destroy(
    auth: Auth<User>,
    Authenticated(mut user): Authenticated<User>,
    request: Request,
) -> laravel::Result<Response> {
    if user.must_cancel_subscription_before_deleting().await? {
        return Ok(subscription_error(
            &request,
            "Please cancel your subscription before deleting your account.",
        ));
    }

    let _: Deletion = request.validate().await?;

    if let Some(mut subscription) = user.unpaid_subscription().await?
        && let Err(error) = subscriptions::cancel_now(&user, &mut subscription).await
    {
        subscriptions::report_stripe_error(error)?;

        return Ok(subscription_error(
            &request,
            "We could not cancel your subscription. Please try again in a few minutes.",
        ));
    }

    auth.logout().await?;
    user.mark_as_deleted().await?;

    let response = Redirect::to(laravel::url::to("/")).into_response();

    Ok(transient_token::forget(&request, response))
}

/// Back to the form with the message under `subscription`.
fn subscription_error(request: &Request, message: &str) -> Response {
    back(request)
        .with_errors(InvalidInput::new().with("subscription", translate(message)))
        .into_response()
}

// @parity route:GET /settings/delete-account
// @parity inertia:settings/delete-account
pub async fn delete_account(Authenticated(user): Authenticated<User>) -> laravel::Result<Page> {
    Ok(inertia::render(
        "settings/delete-account",
        props! {
            "mustCancelSubscription" => user.must_cancel_subscription_before_deleting().await?,
            "cancelsUnpaidSubscription" => user.unpaid_subscription().await?.is_some(),
        },
    ))
}

//! `OnboardingController::currency`: the currency the user is quoted in, from the guess step.

use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::{Rule, Rules, Valid, ValidatesRequest};

use super::answers::{answers_column, stored_answers};
use crate::currencies;
use crate::models::User;

/// `UpdateOnboardingCurrencyRequest`: the same closed list the profile form offers, since this is
/// the same column.
// @parity form-request:App\Http\Requests\UpdateOnboardingCurrencyRequest
#[laravel::input]
pub struct OnboardingCurrency {
    #[validate(required)]
    currency_code: String,
}

impl ValidatesRequest for OnboardingCurrency {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(rules.field(
            "currency_code",
            [Rule::one_of(currencies::primary_codes().collect::<Vec<_>>())],
        ))
    }
}

/// Like Settings, nothing else is rewritten with the currency, except the spending guess: it is
/// stored in the minor units of the currency it was made in and would be read back in the new one,
/// so it is forgotten and the step asks again.
// @parity route:PATCH /onboarding/currency
pub async fn update(
    Authenticated(mut user): Authenticated<User>,
    Valid(form): Valid<OnboardingCurrency>,
) -> laravel::Result<Response> {
    if user.currency_code != form.currency_code {
        let mut answers = stored_answers(&user);
        answers.shift_remove("spending_guess");

        update!(user {
            currency_code: form.currency_code,
            onboarding_answers: Some(answers_column(answers)),
        })
        .await?;
    }

    Ok(Redirect::back().into_response())
}

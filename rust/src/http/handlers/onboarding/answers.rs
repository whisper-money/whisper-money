//! `OnboardingController::answers`: what the user told the onboarding about themselves.

use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::{Sometimes, Valid};
use serde_json::{Map, Value, json};

use crate::models::User;

/// `StoreOnboardingAnswersRequest`. Every answer is optional because each step saves as it is
/// answered. The choices mirror `step-goal.tsx` and `step-today.tsx`.
// @parity form-request:App\Http\Requests\StoreOnboardingAnswersRequest
#[laravel::input]
#[validate(anyone)]
pub struct OnboardingAnswers {
    #[validate(one_of(["keep-more", "understand", "debt", "save-for"]))]
    goal: Sometimes<String>,
    #[validate(one_of(["head", "spreadsheet", "another-app", "none"]))]
    today: Sometimes<String>,
    /// In the minor units of the user's own currency. The ceiling isn't the slider's own range,
    /// which is in that currency: it only keeps a hand-rolled request from writing something absurd.
    #[validate(min_value(0), max_value(100_000_000))]
    spending_guess: Sometimes<i64>,
}

/// Merged rather than replaced: a user who drops out after the second question leaves the first
/// behind instead of overwriting it with a half-empty payload.
// @parity route:POST /onboarding/answers
pub async fn store(
    Authenticated(mut user): Authenticated<User>,
    Valid(form): Valid<OnboardingAnswers>,
) -> laravel::Result<Response> {
    let mut answers = Map::new();
    if let Some(goal) = form.goal.present() {
        answers.insert("goal".to_owned(), json!(goal));
    }
    if let Some(today) = form.today.present() {
        answers.insert("today".to_owned(), json!(today));
    }
    if let Some(guess) = form.spending_guess.present() {
        answers.insert("spending_guess".to_owned(), json!(guess));
    }
    remember(&mut user, answers).await?;

    Ok(Redirect::back().into_response())
}

/// Merges `answers` onto the user's `onboarding_answers`.
///
/// # Errors
///
/// Fails when the user can't be saved.
pub(super) async fn remember(user: &mut User, answers: Map<String, Value>) -> laravel::Result<()> {
    let mut merged = stored_answers(user);
    merged.extend(answers);

    update!(user {
        onboarding_answers: Some(answers_column(merged))
    })
    .await
}

/// The answers as PHP's array cast writes them: an empty list is `[]`, not `{}`.
pub(super) fn answers_column(answers: Map<String, Value>) -> Value {
    if answers.is_empty() {
        Value::Array(Vec::new())
    } else {
        Value::Object(answers)
    }
}

/// The answers stored so far; none is an empty list in PHP's array cast.
pub(super) fn stored_answers(user: &User) -> Map<String, Value> {
    user.onboarding_answers
        .as_ref()
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

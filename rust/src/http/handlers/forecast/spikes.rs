//! `App\Http\Controllers\Forecast\ForecastSpikeController`: "was it a one-off or does it repeat?":
//! a one-off leaves the charge out of the estimate, and one that repeats becomes a yearly line from
//! it, unless the user already has that line. Without Pro a line only lands within the months the
//! user sees, like any other.

use laravel::prelude::*;
use laravel::validation::invalid;
use serde_json::Value;

use super::scope;
use crate::enums::ForecastSpikeAnswer;
use crate::http::handlers::translate;
use crate::http::redirects::back;
use crate::models::concerns::{Archivable, SoftDeletes};
use crate::models::{ForecastItem, Transaction, User};
use crate::rules::RawInput;
use crate::services::forecast::item_writer::{self, NewForecastLine};
use crate::services::forecast::suggestions::ForecastCandidate;
use crate::services::forecast::{edit_window, spike_answers};

/// `StoreForecastSpikeAnswerRequest`: the answer about one of the user's transactions in the space
/// they are in.
// @parity form-request:App\Http\Requests\Forecast\StoreForecastSpikeAnswerRequest
fn validated(body: &Value) -> laravel::Result<ForecastSpikeAnswer> {
    let mut input = RawInput::default();
    let answer = input
        .required("answer", body.get("answer"))
        .and_then(|value| scope::choice::<ForecastSpikeAnswer>(&mut input, "answer", value, &["one_off", "repeats"]));

    Ok(input.validated(answer)?)
}

/// Answers whether a charge was a one-off.
// @parity route:POST /forecast/spikes/{transaction}
pub async fn store(
    Authenticated(mut user): Authenticated<User>,
    mut transaction: Transaction,
    request: Request,
) -> laravel::Result<Redirect> {
    let space_id = user.active_space().await?.id;
    scope::owned_transaction(&user, space_id, &transaction).await?;
    let answer = validated(&scope::body(&request)?)?;

    let Some(candidate) = spike_answers::answer(&mut transaction, answer).await? else {
        return Ok(back(&request));
    };
    if already_planned(&user, &candidate).await? {
        return Ok(back(&request));
    }
    if !edit_window::allows_new_date(&user, candidate.next_date).await? {
        invalid!(answer => translate("With the free plan you can plan the next month only."));
    }
    item_writer::create(&user, space_id, NewForecastLine::from_candidate(&candidate)).await?;

    Ok(back(&request))
}

/// Whether the user already plans the candidate: a line of its account and frequency, with its
/// fingerprint, or on its date when it has none.
async fn already_planned(user: &User, candidate: &ForecastCandidate) -> laravel::Result<bool> {
    let mut condition = ForecastItem::user_id.eq(user.id)
        & ForecastItem::not_deleted()
        & ForecastItem::not_archived()
        & ForecastItem::account_id.eq(candidate.account_id)
        & ForecastItem::frequency.eq(candidate.frequency);
    condition &= match &candidate.fingerprint {
        Some(fingerprint) => ForecastItem::fingerprint.eq(fingerprint.clone()),
        None => ForecastItem::anchor_date.eq(candidate.next_date),
    };

    ForecastItem::query().filter(condition).exists().await
}

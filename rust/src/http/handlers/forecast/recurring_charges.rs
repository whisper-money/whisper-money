//! The Transactions page's "Recurring charges" panel:
//! one charge's last 12 months (`ForecastRecurringChargeController`), what the user says it is
//! (`ForecastRecurringKindController`) and the charges they have seen
//! (`ForecastRecurringViewController`).

use laravel::db;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::{Field, Rule, RuleError, Rules, Sometimes, ValidRequest, ValidatesRequest, ValidationRule};
use serde_json::Value;

use crate::enums::{RecurringChargeKind, RecurringChargeKindSource};
use crate::http::redirects::back;
use crate::models::{ForecastRecurringKind, User};
use crate::services::forecast::recurring::{self, RecurringCharge};

/// `size:40` on a string: a charge's key, a SHA-1 in hex.
pub struct ChargeKey;

impl ValidationRule for ChargeKey {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        match field.value.and_then(|value| value.as_str()) {
            Some(key) if key.chars().count() != 40 => Err(field.reject("The :attribute field must be 40 characters.")),
            _ => Ok(()),
        }
    }
}

/// The charge with `key`, worked out again from the history: a 404 when the user doesn't pay it
/// (any more) in their space (`RecurringChargeRequest::charge()`).
async fn charge(user: &User, space_id: Uuid, key: &str) -> laravel::Result<RecurringCharge> {
    recurring::find(user, space_id, key)
        .await?
        .ok_or_else(|| laravel::abort(404))
}

/// Whether a path segment is one the charge route takes: a lowercase SHA-1, as its
/// `where('key', '[0-9a-f]{40}')` constraint, which the router here has no equivalent of.
fn is_charge_key(key: &str) -> bool {
    key.len() == 40
        && key
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Another method on a charge's path: a `405`, as for any route, when the segment is a charge
/// key, and otherwise a `404`, as PHP finds no route there (`/forecast/recurring-charges/drops`).
pub async fn other_method(Params(key): Params<String>) -> laravel::Result<Response> {
    Err(laravel::abort(if is_charge_key(&key) { 405 } else { 404 }))
}

/// Another method on `/forecast/recurring-charges/kinds` or `…/views`: a `405`, as PHP answers
/// for a path a route of another method takes.
pub async fn method_not_allowed() -> laravel::Result<Response> {
    Err(laravel::abort(405))
}

/// One charge's last 12 months: what it took each month and the transactions it was detected from.
// @parity route:GET /forecast/recurring-charges/{key}
// @parity form-request:App\Http\Requests\Forecast\ShowRecurringChargeRequest
// @parity form-request:App\Http\Requests\Forecast\RecurringChargeRequest
pub async fn show(
    Authenticated(mut user): Authenticated<User>,
    Params(key): Params<String>,
) -> laravel::Result<Json<Value>> {
    if !is_charge_key(&key) {
        return Err(laravel::abort(404));
    }
    let space_id = user.active_space().await?.id;
    let charge = charge(&user, space_id, &key).await?;

    Ok(Json(recurring::history_of(&user, &charge).await?))
}

/// `UpdateRecurringChargeKindRequest`.
// @parity form-request:App\Http\Requests\Forecast\UpdateRecurringChargeKindRequest
#[laravel::input]
pub struct UpdateRecurringChargeKind {
    #[validate(required, string, ChargeKey)]
    key: String,
    /// `null` puts the charge back to unclassified; leaving it out is an error (`present`).
    #[validate(invalid = "The selected kind is invalid.")]
    kind: Sometimes<Option<RecurringChargeKind>>,
}

impl ValidatesRequest for UpdateRecurringChargeKind {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(if self.kind.is_missing() {
            rules.field("kind", [Rule::custom(NotPresent)])
        } else {
            rules
        })
    }
}

struct NotPresent;

impl ValidationRule for NotPresent {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        Err(field.reject("The :attribute field must be present."))
    }
}

/// Says a charge is a subscription, a fixed cost or not recurring, over whatever the AI said, or
/// puts it back to unclassified without sending it to the AI again.
// @parity route:PUT /forecast/recurring-charges/kinds
pub async fn update_kind(
    Authenticated(mut user): Authenticated<User>,
    input: ValidRequest<UpdateRecurringChargeKind>,
) -> laravel::Result<Redirect> {
    let (form, request) = input.into_parts();
    let space_id = user.active_space().await?.id;
    let charge = charge(&user, space_id, &form.key).await?;
    let kind = form.kind.present().copied().flatten();

    let existing = ForecastRecurringKind::query()
        .filter(
            ForecastRecurringKind::user_id.eq(user.id)
                & ForecastRecurringKind::space_id.eq(Some(space_id))
                & ForecastRecurringKind::charge_key.eq(charge.key.clone()),
        )
        .first()
        .await?;
    match existing {
        Some(mut row) => {
            update!(row {
                kind: kind,
                source: RecurringChargeKindSource::User,
            })
            .await?;
        }
        None => {
            create!(ForecastRecurringKind {
                user_id: user.id,
                space_id: Some(space_id),
                charge_key: charge.key,
                kind: kind,
                source: RecurringChargeKindSource::User,
            })
            .await?;
        }
    }

    Ok(back(&request))
}

/// `MarkRecurringChargesSeenRequest`.
// @parity form-request:App\Http\Requests\Forecast\MarkRecurringChargesSeenRequest
#[laravel::input]
pub struct MarkRecurringChargesSeen {
    /// At most 500: more than any space has charges, a bound on what one request writes.
    #[validate(required, list, max_items(500), each(required, string, ChargeKey))]
    keys: Vec<String>,
}

impl ValidatesRequest for MarkRecurringChargesSeen {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        request.authenticated().await
    }

    /// `distinct` on `keys.*`: every key another one repeats fails under its own index, as PHP
    /// reports it.
    async fn rules(&self, _request: &Request, mut rules: Rules) -> laravel::Result<Rules> {
        for (index, key) in self.keys.iter().enumerate() {
            if self.keys.iter().filter(|other| *other == key).count() > 1 {
                rules = rules.field(format!("keys.{index}"), [Rule::custom(Repeated)]);
            }
        }

        Ok(rules)
    }
}

struct Repeated;

impl ValidationRule for Repeated {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        Err(field.reject("The :attribute field has a duplicate value."))
    }
}

/// The charges the panel showed are seen: none of them is new any more. A key already seen keeps
/// the first time.
// @parity route:POST /forecast/recurring-charges/views
pub async fn mark_seen(
    Authenticated(mut user): Authenticated<User>,
    input: ValidRequest<MarkRecurringChargesSeen>,
) -> laravel::Result<Redirect> {
    let (form, request) = input.into_parts();
    let space_id = user.active_space().await?.id;
    let seen_at = laravel::now().timestamp();
    let rows: Vec<_> = form
        .keys
        .into_iter()
        .map(|key| {
            db::values! {
                id: laravel::str::uuid7(),
                user_id: user.id,
                space_id: space_id,
                charge_key: key,
                seen_at: seen_at,
            }
        })
        .collect();
    db::table("forecast_recurring_views").insert_or_ignore(rows).await?;

    Ok(back(&request))
}

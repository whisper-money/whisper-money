//! The way down to the free plan: the confirmation of what it costs, giving it up, and the survey
//! on the way out.

use laravel::http::StatusCode;
use laravel::inertia::{self, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::{Rule, Rules, ValidRequest, ValidatesRequest};
use serde_json::Value;

use super::{is_former_subscriber_with_banks, to_dashboard};
use crate::actions::open_banking::disconnect_banking_connection;
use crate::config::subscriptions::Subscriptions;
use crate::enums::{FreePlanSurveyReason, PaywallGate};
use crate::http::current_user;
use crate::http::handlers::api_v1::enum_values;
use crate::http::middleware::to_paywall;
use crate::models::{BankingConnection, FreePlanSurveyResponse, Transaction, User};

/// What the free plan takes from this user: their banks by name, their movements by count. Someone
/// with nothing to give up isn't asked to confirm it.
// @parity route:GET /subscribe/free-plan
// @parity inertia:subscription/free-plan
pub async fn show(Authenticated(user): Authenticated<User>) -> laravel::Result<Response> {
    if user.has_pro_plan().await? || !user.can_escape_to_free_plan().await? {
        return Ok(to_paywall());
    }
    if !user.has_paid_features_to_give_up().await? {
        return Ok(to_dashboard());
    }

    let mut banks: Vec<String> = Vec::new();
    for connection in user.banking_connections().order_by(BankingConnection::id).get().await? {
        if !connection.aspsp_name.is_empty() && !banks.contains(&connection.aspsp_name) {
            banks.push(connection.aspsp_name);
        }
    }
    // Only the two gates with something to give up lead here.
    let gate = if is_former_subscriber_with_banks(&user).await? {
        PaywallGate::FormerSubscriber
    } else {
        PaywallGate::Hard
    };

    Ok(inertia::render(
        "subscription/free-plan",
        props! {
            banks => banks,
            transactionsCount => user.transactions().filter(Transaction::without_estimates()).count().await?,
            hasAiConsent => user.has_active_ai_consent().await?,
            gate => gate,
        },
    )
    .into_response())
}

/// Gives up what the paid plan gates: every bank is disconnected, keeping what it imported, and the
/// AI consent revoked. The paywall counts as seen, or the `subscribed` gate would bounce the user
/// straight back to it.
///
/// Only for someone the paywall is holding, and once the delay after onboarding is up.
// @parity route:POST /subscribe/free-plan
// @parity form-request:App\Http\Requests\ChooseFreePlanRequest
pub async fn store(Authenticated(mut user): Authenticated<User>) -> laravel::Result<Response> {
    let may_choose = Subscriptions::current().await?.enabled
        && !user.has_pro_plan().await?
        && user.can_escape_to_free_plan().await?;
    if !may_choose {
        return Err(laravel::abort(403));
    }

    for mut connection in user.banking_connections().order_by(BankingConnection::id).get().await? {
        disconnect_banking_connection(&mut connection, false).await?;
    }
    user.revoke_ai_consent().await?;
    update!(user {
        paywall_seen_at: Some(laravel::now().timestamp())
    })
    .await?;

    Ok(to_dashboard())
}

const MAX_DETAILS_LENGTH: usize = 1000;

/// `StoreFreePlanSurveyResponseRequest`: only for someone the paywall can be holding.
// @parity form-request:App\Http\Requests\StoreFreePlanSurveyResponseRequest
#[laravel::input]
pub struct FreePlanSurvey {
    reason: Option<Value>,
    details: Option<Value>,
}

impl ValidatesRequest for FreePlanSurvey {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        let Some(user) = current_user(request).await? else {
            return Ok(false);
        };

        Ok(Subscriptions::current().await?.enabled && !user.has_pro_plan().await?)
    }

    async fn rules(&self, _request: &Request, rules: Rules) -> laravel::Result<Rules> {
        Ok(rules
            .field(
                "reason",
                [Rule::required(), Rule::one_of(enum_values(&FreePlanSurveyReason::ALL))],
            )
            .field("details", [Rule::string(), Rule::max_length(MAX_DETAILS_LENGTH)]))
    }
}

/// Stores why the user stays on the free plan, with the gate read off the user rather than the page.
/// The free text only belongs to "Other reason": anything left in it otherwise is stale. No
/// redirect: the page that asked decides where the user goes next.
// @parity route:POST /subscribe/free-plan/survey
pub async fn survey(
    Authenticated(user): Authenticated<User>,
    input: ValidRequest<FreePlanSurvey>,
) -> laravel::Result<StatusCode> {
    let (survey, _) = input.into_parts();
    let reason: FreePlanSurveyReason = serde_json::from_value(survey.reason.unwrap_or_default())?;
    let details = survey
        .details
        .as_ref()
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|details| reason == FreePlanSurveyReason::Other && !details.is_empty())
        .map(str::to_owned);

    create!(FreePlanSurveyResponse {
        user_id: user.id,
        reason: reason,
        details: details,
        gate: user.paywall_gate().await?,
    })
    .await?;

    Ok(StatusCode::NO_CONTENT)
}

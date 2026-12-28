//! `App\Http\Controllers\SubscriptionController`, the pages under `/subscribe`: the paywall, the way
//! to Stripe's checkout and back, and the way down to the free plan.

pub mod checkout;
pub mod free_plan;
pub mod second_offer;

use laravel::inertia::{self, props};
use laravel::model::update;
use laravel::prelude::*;
use laravel::session::Session;
use serde_json::{Value, json};

use crate::enums::UpsellSource;
use crate::models::{Account, Transaction, User, model_date};
use crate::services::subscribed_plan;

#[laravel::query]
pub struct PaywallQuery {
    source: Option<Value>,
}

/// The paywall, or the paused screen: a paused plan is resumed, never sold again.
// @parity route:GET /subscribe
// @parity inertia:subscription/paywall
// @parity inertia:subscription/paused
pub async fn index(
    Authenticated(mut user): Authenticated<User>,
    session: Session,
    Query(query): Query<PaywallQuery>,
) -> laravel::Result<Response> {
    if user.has_pro_plan().await? {
        // Kept for the dashboard: "Resume now" on the paused screen comes back here with its
        // confirmation.
        session.reflash();

        return Ok(to_dashboard());
    }

    if user.has_paused_subscription().await? {
        let pause = subscribed_plan::pause_details(&user).await?;

        return Ok(inertia::render("subscription/paused", props! { pause => pause }).into_response());
    }

    let can_use_free_plan = !user.has_paid_features_to_give_up().await?;
    // Seen, so the `subscribed` gate stops sending them here.
    if can_use_free_plan && !user.has_seen_paywall() {
        update!(user {
            paywall_seen_at: Some(laravel::now().timestamp())
        })
        .await?;
    }

    Ok(inertia::render(
        "subscription/paywall",
        props! {
            stats => stats(&user).await?,
            canUseFreePlan => can_use_free_plan,
            canEscapeToFreePlan => user.can_escape_to_free_plan().await?,
            canManageConnectionsForFreePlan => is_former_subscriber_with_banks(&user).await?,
            source => UpsellSource::for_paywall(query.source.as_ref()),
        },
    )
    .into_response())
}

/// Whether the paywall shows the screen for someone who paid and stopped with a bank still
/// connected, rather than the one for a user who never paid.
async fn is_former_subscriber_with_banks(user: &User) -> laravel::Result<bool> {
    Ok(user.is_onboarded() && user.has_bank_connected().await? && user.has_canceled_subscription().await?)
}

/// What the user already has here: `UserSetupStats`, which leaves the onboarding estimates out, plus
/// what Standard would take off their hands and when a former plan ended.
async fn stats(user: &User) -> laravel::Result<Value> {
    let kept_by_hand = Account::archived_at.is_null() & Account::banking_connection_id.is_null();
    let ended_at = user
        .default_subscription()
        .await?
        .and_then(|subscription| subscription.ends_at);

    Ok(json!({
        "accountsCount": user.accounts().count().await?,
        "transactionsCount": user.transactions().filter(Transaction::without_estimates()).count().await?,
        "categoriesCount": user.categories().count().await?,
        "rulesCount": user.automation_rules().count().await?,
        "connectionsCount": user.banking_connections().count().await?,
        "uncategorizedCount": user
            .transactions()
            .filter(Transaction::pending_ai_categorization())
            .count()
            .await?,
        "manualAccountsCount": user.accounts().filter(kept_by_hand).count().await?,
        "endedAt": ended_at.map(model_date::iso8601),
    }))
}

fn to_dashboard() -> Response {
    Redirect::to(laravel::url::to("/dashboard")).into_response()
}

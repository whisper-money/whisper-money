//! The dashboard, where signing in lands. The dashboard on screen (the system one, or one of the
//! user's own on the paid plan) and, deferred in one follow-up request, every card's figures.

use std::sync::Arc;

use laravel::inertia::{self, Page, Prop, props};
use laravel::prelude::*;
use serde_json::Value;

use crate::features;
use crate::models::User;
use crate::services::ai_connector;
use crate::services::dashboards::{self, MonthCashflow, setup, widgets};
use crate::services::forecast::dashboard_alert;
use crate::services::label_spending;
use crate::services::monthly_summary;
use crate::services::savings_goals::monthly::{self, MonthlyGoals};

/// The deferred group every card's figures arrive in.
const GROUP: &str = "dashboard";

#[laravel::query]
pub struct Selection {
    dashboard: Option<String>,
}

/// The page and all its props, some of them deferred or lazy.
pub async fn show(
    Authenticated(user): Authenticated<User>,
    Query(selection): Query<Selection>,
) -> laravel::Result<Page> {
    let requested = selection.dashboard;
    let forecast = user.features().active(features::forecast).await?;
    let ai_connector_notice = user.features().active(features::ai_connector_notice).await?;
    let owner = || user.clone();
    let asked = || requested.clone();
    let month = Arc::new(MonthCashflow::default());
    let goals = Arc::new(MonthlyGoals::default());

    Ok(inertia::render(
        "dashboard",
        props! {
            dashboards => { let user = owner(); deferred(async move || widgets::owned_dashboards(&user).await) },
            defaultDashboardId => {
                let user = owner();
                inertia::lazy(async move || widgets::default_dashboard_id(&user).await)
            },
            selectedDashboard => {
                let (user, requested) = (owner(), asked());
                inertia::lazy(async move || selected_dashboard(&user, requested.as_deref()).await)
            },
            userWidgets => {
                let (user, requested) = (owner(), asked());
                deferred(async move || widgets::user_widgets(&user, requested.as_deref()).await)
            },
            widgetDefinitions => {
                let user = owner();
                deferred(async move || widgets::widget_definitions(&user).await)
            },
            spendingWindow => dashboards::date_strings(dashboards::last_thirty_days(&user)),
            monthlySummary => { let user = owner(); deferred(async move || monthly_summary::dashboard_notice(&user).await) },
            setupChecklist => { let user = owner(); deferred(async move || setup::setup_checklist(&user).await) },
            firstDashboardState => {
                let (user, requested) = (owner(), asked());
                inertia::lazy(async move || first_dashboard_state(&user, requested.as_deref()).await)
            },
            netWorthEvolution => {
                let user = owner();
                deferred(async move || dashboards::net_worth_evolution(&user).await)
            },
            topCategories => {
                let (user, month) = (owner(), Arc::clone(&month));
                deferred(async move || dashboards::top_categories(&user, &month).await)
            },
            topLabels => {
                let user = owner();
                deferred(async move || {
                    label_spending::top_for_period(&user, dashboards::last_thirty_days(&user)).await
                })
            },
            cashflowSummary => {
                let (user, month) = (owner(), Arc::clone(&month));
                deferred(async move || dashboards::cashflow_summary(&user, &month).await)
            },
            spendingLimit => { let user = owner(); deferred(async move || dashboards::spending_limit(&user).await) },
            creditCardUsage => {
                let user = owner();
                deferred(async move || dashboards::credit_card_usage(&user).await)
            },
            monthlySavingsGoals => {
                let (user, goals) = (owner(), Arc::clone(&goals));
                deferred(async move || monthly::running_goals(&user, &goals).await)
            },
            monthlySavingsLastMonth => {
                let (user, goals) = (owner(), Arc::clone(&goals));
                deferred(async move || monthly::last_month(&user, &goals).await)
            },
            if forecast {
                forecastAlert => {
                    let user = owner();
                    inertia::lazy(async move || dashboard_alert::for_user(&mut user.clone()).await)
                },
            }
            if ai_connector_notice {
                aiConnectorNotice => {
                    let (user, requested) = (owner(), asked());
                    // In a request of its own: six months of foreign movements may have rates to
                    // fetch, and no other card should wait for them.
                    inertia::defer(async move || connector_notice(&user, requested.as_deref()).await)
                        .group("ai-connector-notice")
                },
            }
        },
    ))
}

async fn selected_dashboard(user: &User, requested: Option<&str>) -> laravel::Result<Option<Value>> {
    match widgets::selected_dashboard(user, requested).await? {
        Some(dashboard) => widgets::present_dashboard(&dashboard).await.map(Some),
        None => Ok(None),
    }
}

/// Only the system dashboard draws the state: a dashboard of the user's own has none.
async fn first_dashboard_state(user: &User, requested: Option<&str>) -> laravel::Result<Option<Value>> {
    match widgets::selected_dashboard(user, requested).await? {
        Some(_) => Ok(None),
        None => setup::first_dashboard_state(user).await,
    }
}

/// Only the system dashboard draws the notice.
async fn connector_notice(user: &User, requested: Option<&str>) -> laravel::Result<Option<Value>> {
    match widgets::selected_dashboard(user, requested).await? {
        Some(_) => Ok(None),
        None => ai_connector::notice_for(user).await,
    }
}

/// A prop of the deferred group the page fetches right after its first paint.
fn deferred<F, Fut, T>(callback: F) -> Prop
where
    F: FnOnce() -> Fut + Send + 'static,
    Fut: Future<Output = laravel::Result<T>> + Send + 'static,
    T: serde::Serialize + 'static,
{
    inertia::defer(callback).group(GROUP)
}

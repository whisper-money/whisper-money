//! `App\Http\Controllers\DashboardController`: the dashboard, where signing in lands. The dashboard
//! on screen (the system one, or one of the user's own on the paid plan) and, deferred in one
//! follow-up request, every card's figures.

use std::collections::HashMap;

use laravel::db::{self, FromRow};
use laravel::inertia::{self, Page, Prop, props};
use laravel::model::ModelList;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde_json::{Map, Value, json};

use crate::features;
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, Dashboard, DashboardPolicy, DashboardWidget, User, WidgetDefinition, WidgetRevision};
use crate::services::credit_cards::CreditCardStatements;
use crate::services::period::Period;
use crate::services::{account_metrics, cashflow_aggregate, category_spending, dashboards, label_spending};
use crate::support::dates::add_months_overflowing;

/// The `?dashboard=` value that opens the system dashboard, whatever the default is.
const SYSTEM_DASHBOARD: &str = "system";

/// The deferred group every card's figures arrive in.
const GROUP: &str = "dashboard";

#[laravel::query]
pub struct Selection {
    dashboard: Option<String>,
}

/// The page and every prop PHP sends, deferred or lazy as PHP's are.
///
/// Partial: `monthlySummary` is always null (the monthly summaries, C5), `monthlySavingsGoals` and
/// `monthlySavingsLastMonth` are what a user without monthly savings goals gets (`[]`, null: the
/// savings goal stats, B10), and behind the Forecast flag `forecastAlert` is always null (the
/// forecast alerts, C7–C10). The shell's user collections are shared props (A10b).
// @parity route:GET /dashboard partial
// @parity inertia:dashboard partial
pub async fn show(
    Authenticated(user): Authenticated<User>,
    Query(selection): Query<Selection>,
) -> laravel::Result<Page> {
    let requested = selection.dashboard;
    let forecast = user.features().active(features::forecast).await?;
    let owner = || user.clone();
    let asked = || requested.clone();

    Ok(inertia::render(
        "dashboard",
        props! {
            dashboards => { let user = owner(); deferred(async move || owned_dashboards(&user).await) },
            defaultDashboardId => {
                let user = owner();
                inertia::lazy(async move || default_dashboard_id(&user).await)
            },
            selectedDashboard => {
                let (user, requested) = (owner(), asked());
                inertia::lazy(async move || selected_dashboard_props(&user, requested.as_deref()).await)
            },
            userWidgets => {
                let (user, requested) = (owner(), asked());
                deferred(async move || user_widgets(&user, requested.as_deref()).await)
            },
            widgetDefinitions => { let user = owner(); deferred(async move || widget_definitions(&user).await) },
            spendingWindow => date_strings(last_thirty_days(&user)),
            monthlySummary => deferred(async move || Ok::<_, laravel::Error>(Value::Null)),
            setupChecklist => { let user = owner(); deferred(async move || dashboards::setup_checklist(&user).await) },
            firstDashboardState => {
                let (user, requested) = (owner(), asked());
                inertia::lazy(async move || first_dashboard_state(&user, requested.as_deref()).await)
            },
            netWorthEvolution => { let user = owner(); deferred(async move || net_worth_evolution(&user).await) },
            topCategories => { let user = owner(); deferred(async move || top_categories(&user).await) },
            topLabels => {
                let user = owner();
                deferred(async move || label_spending::top_for_period(user.id, last_thirty_days(&user)).await)
            },
            cashflowSummary => { let user = owner(); deferred(async move || cashflow_summary(&user).await) },
            spendingLimit => { let user = owner(); deferred(async move || spending_limit(&user).await) },
            creditCardUsage => { let user = owner(); deferred(async move || credit_card_usage(&user).await) },
            monthlySavingsGoals => deferred(async move || Ok::<_, laravel::Error>(Vec::<Value>::new())),
            monthlySavingsLastMonth => deferred(async move || Ok::<_, laravel::Error>(Value::Null)),
            if forecast {
                forecastAlert => Value::Null,
            }
        },
    ))
}

async fn default_dashboard_id(user: &User) -> laravel::Result<Option<Uuid>> {
    Ok(if can_build_dashboards(user).await? {
        user.default_dashboard_id
    } else {
        None
    })
}

async fn selected_dashboard_props(user: &User, requested: Option<&str>) -> laravel::Result<Option<Value>> {
    match selected_dashboard(user, requested).await? {
        Some(dashboard) => present_dashboard(&dashboard).await.map(Some),
        None => Ok(None),
    }
}

/// Only the system dashboard draws the state: a dashboard of the user's own has none.
async fn first_dashboard_state(user: &User, requested: Option<&str>) -> laravel::Result<Option<Value>> {
    match selected_dashboard(user, requested).await? {
        Some(_) => Ok(None),
        None => dashboards::first_dashboard_state(user).await,
    }
}

/// `CashflowSummaryService::forComparedPeriods` over the owner's current month.
async fn cashflow_summary(user: &User) -> laravel::Result<Value> {
    let period = current_month(user);
    cashflow_aggregate::summary(user.id, &user.currency_code, period, period.previous()).await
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

/// Building and choosing dashboards is the paid plan's (`DashboardPolicy::create`).
async fn can_build_dashboards(user: &User) -> laravel::Result<bool> {
    user.can(DashboardPolicy::create, ()).await
}

/// The dashboard asked for in `?dashboard=`, else the user's default; `None` is the system one. A
/// link to a dashboard that is gone or not the user's falls back to the default, and off the paid
/// plan the default is the system dashboard again.
async fn selected_dashboard(user: &User, requested: Option<&str>) -> laravel::Result<Option<Dashboard>> {
    if requested == Some(SYSTEM_DASHBOARD) {
        return Ok(None);
    }

    if let Some(id) = requested
        .filter(|id| !id.is_empty())
        .and_then(|id| Uuid::parse_str(id).ok())
    {
        let dashboard = Dashboard::query()
            .filter(Dashboard::id.eq(id) & Dashboard::user_id.eq(user.id))
            .first()
            .await?;
        if dashboard.is_some() {
            return Ok(dashboard);
        }
    }

    match user.default_dashboard_id {
        Some(id) if can_build_dashboards(user).await? => Dashboard::query().filter(Dashboard::id.eq(id)).first().await,
        _ => Ok(None),
    }
}

/// The user's own dashboards, for the picker.
async fn owned_dashboards(user: &User) -> laravel::Result<Vec<Value>> {
    let dashboards = Dashboard::query()
        .filter(Dashboard::user_id.eq(user.id))
        .order_by(Dashboard::position)
        .order_by(Dashboard::created_at)
        .get()
        .await?;

    Ok(dashboards
        .iter()
        .map(|dashboard| json!({ "id": dashboard.id, "name": dashboard.name, "position": dashboard.position }))
        .collect())
}

/// The dashboard on screen with its widgets, in their order.
async fn present_dashboard(dashboard: &Dashboard) -> laravel::Result<Value> {
    let widgets = DashboardWidget::query()
        .filter(DashboardWidget::dashboard_id.eq(dashboard.id))
        .order_by(DashboardWidget::position)
        .get()
        .await?;

    Ok(json!({
        "id": dashboard.id,
        "name": dashboard.name,
        "widgets": widgets.iter().map(|widget| json!({
            "id": widget.id,
            "system_widget": widget.system_widget,
            "widget_definition_id": widget.widget_definition_id,
            "position": widget.position,
            "width": widget.width,
            "height": widget.height,
            "config": widget.config,
        })).collect::<Vec<_>>(),
    }))
}

/// The user widgets on the dashboard on screen, by id: module, manifest, state, last error and the
/// revisions to go back to. None off the paid plan, nor on the system dashboard.
async fn user_widgets(user: &User, requested: Option<&str>) -> laravel::Result<Value> {
    let Some(dashboard) = selected_dashboard(user, requested).await? else {
        return Ok(json!([]));
    };
    if !user.can(DashboardPolicy::read_widget_data, &dashboard).await? {
        return Ok(json!([]));
    }

    let mut widgets = WidgetDefinition::query()
        .filter(WidgetDefinition::on_dashboard(&dashboard))
        .get()
        .await?;
    widgets
        .load(WidgetDefinition::revisions.query(|revisions| revisions.order_by(WidgetRevision::number.desc())))
        .await?;
    if widgets.is_empty() {
        return Ok(json!([]));
    }

    Ok(Value::Object(
        widgets
            .iter()
            .map(|widget| (widget.id.to_string(), present_user_widget(widget)))
            .collect(),
    ))
}

fn present_user_widget(widget: &WidgetDefinition) -> Value {
    json!({
        "id": widget.id,
        "name": widget.name,
        "revision": widget.revision,
        "js": widget.compiled_js,
        "manifest": widget.manifest,
        "state": state_values(widget),
        "last_error": widget.last_error,
        "last_error_at": widget.last_error_at.map(iso8601),
        "revisions": widget.revisions.iter().map(|revision| json!({
            "number": revision.number,
            "created_via": revision.created_via,
            "restored_from": revision.restored_from,
            "created_at": revision.created_at.map(iso8601),
        })).collect::<Vec<_>>(),
    })
}

/// Every key the manifest declares with its stored value, or its default (`stateValues`). A record
/// is always an object, even an empty one.
fn state_values(widget: &WidgetDefinition) -> Value {
    let mut values = Map::new();
    let Some(declarations) = widget.manifest.get("state").and_then(Value::as_object) else {
        return Value::Object(values);
    };

    for (key, declaration) in declarations {
        let kind = declaration.get("type").and_then(Value::as_str).unwrap_or_default();
        let stored = widget
            .state
            .as_ref()
            .and_then(|state| state.get(key))
            .map(|entry| entry["value"].clone());
        let value = stored
            .or_else(|| declaration.get("default").cloned())
            .unwrap_or_else(|| match kind {
                "string" => json!(""),
                "number" => json!(0),
                "boolean" => json!(false),
                _ => json!([]),
            });
        let value = match (kind, value) {
            ("record", Value::Array(items)) => Value::Object(
                items
                    .into_iter()
                    .enumerate()
                    .map(|(index, item)| (index.to_string(), item))
                    .collect(),
            ),
            (_, value) => value,
        };
        values.insert(key.clone(), value);
    }

    Value::Object(values)
}

/// `Carbon::toIso8601String()` in the app's timezone, UTC.
fn iso8601(timestamp: Timestamp) -> String {
    timestamp.strftime("%Y-%m-%dT%H:%M:%S+00:00").to_string()
}

/// Every widget the user's agent wrote, for edit mode to place: names and sizes only.
async fn widget_definitions(user: &User) -> laravel::Result<Vec<Value>> {
    if !can_build_dashboards(user).await? {
        return Ok(Vec::new());
    }

    let widgets = WidgetDefinition::query()
        .filter(WidgetDefinition::user_id.eq(user.id))
        .order_by(WidgetDefinition::name)
        .get()
        .await?;

    Ok(widgets
        .iter()
        .map(|widget| json!({ "id": widget.id, "name": widget.name, "size": widget.manifest["size"] }))
        .collect())
}

#[derive(FromRow)]
struct FirstDay {
    account_id: Uuid,
    first_day: Option<Date>,
}

/// The last twelve months up to the owner's own current month, a month an account has no figure
/// for reading null, with since when each account's balance is known (`tracked_since`) and since
/// when one was recorded (`balance_since`).
async fn net_worth_evolution(user: &User) -> laravel::Result<Value> {
    let today = user.local_today();
    let accounts = Account::query()
        .filter(Account::user_id.eq(user.id) & Account::not_deleted())
        .with((Account::bank, Account::real_estate_detail))
        .order_by(Account::position)
        .order_by(Account::name)
        .get()
        .await?;
    let mut evolution = account_metrics::net_worth_evolution(
        &user.currency_code,
        &accounts,
        add_months_overflowing(today, -12),
        today,
        today,
        true,
    )
    .await?;

    let ids: Vec<Uuid> = accounts.iter().map(|account| account.id).collect();
    let first_balances = first_days("account_balances", "balance_date", &ids, false).await?;
    let first_movements = first_days("transactions", "transaction_date", &ids, true).await?;
    if let Some(configs) = evolution["accounts"].as_object_mut() {
        for (id, config) in configs.iter_mut() {
            let id = Uuid::parse_str(id).ok();
            let balance_since = id.and_then(|id| first_balances.get(&id).copied());
            let movement_since = id.and_then(|id| first_movements.get(&id).copied());
            let tracked_since =
                balance_since.map(|balance| movement_since.map_or(balance, |movement| movement.min(balance)));
            config["balance_since"] = json!(balance_since.map(|day| day.to_string()));
            config["tracked_since"] = json!(tracked_since.map(|day| day.to_string()));
        }
    }

    Ok(evolution)
}

/// The earliest `column` of each account's rows of `table` (`withMin()`).
async fn first_days(
    table: &str,
    column: &str,
    ids: &[Uuid],
    soft_deletes: bool,
) -> laravel::Result<HashMap<Uuid, Date>> {
    let mut query = db::table(table).filter(db::col("account_id").is_in(ids.to_vec()));
    if soft_deletes {
        query = query.filter(db::col("deleted_at").is_null());
    }
    let rows = query
        .select((
            "account_id",
            db::raw!(db::AssertSqlSafe(format!("min({column})"))).alias("first_day"),
        ))
        .group_by(["account_id"])
        .get::<FirstDay>()
        .await?;

    Ok(rows
        .into_iter()
        .filter_map(|row| Some((row.account_id, row.first_day?)))
        .collect())
}

/// Where the owner's current month went, by the cashflow card's rules, against the month before.
async fn top_categories(user: &User) -> laravel::Result<Value> {
    let period = current_month(user);
    let spending = category_spending::compared_expense(user, period, None).await?;

    let mut window = date_strings(period);
    window["through"] = json!(user.local_today().to_string());

    Ok(json!({
        "period": window,
        "total": spending.total,
        "categories": spending.categories,
        "uncategorized": {
            "amount": spending.uncategorized,
            "count": category_spending::uncategorized_expense_count(user, period).await?,
        },
        "leaves_out_estimates": category_spending::has_estimates(user, period).await?,
    }))
}

/// The catch-all budget's period in progress: the limit, what the budget itself counts as spent,
/// and the whole days left after today on the owner's clock.
async fn spending_limit(user: &User) -> laravel::Result<Option<Value>> {
    let Some(mut budget) = dashboards::catch_all_budget(user).await? else {
        return Ok(None);
    };
    let Some(period) = budget.current_period().await? else {
        return Ok(None);
    };
    let spent: Option<i64> = db::table("budget_transactions")
        .filter(db::col("budget_period_id").eq(period.id))
        .value(db::raw!("cast(sum(amount) as signed)"))
        .await?;

    Ok(Some(json!({
        "budget_id": period.budget_id,
        "allocated": period.allocated_amount,
        "spent": spent.unwrap_or(0),
        "days_left": (period.end_date - user.local_today()).get_days(),
    })))
}

/// What is in use of each live credit card, keyed by account id.
async fn credit_card_usage(user: &User) -> laravel::Result<Value> {
    let usage = CreditCardStatements::default().live_usage_for(user).await?;
    if usage.is_empty() {
        return Ok(json!([]));
    }

    Ok(Value::Object(
        usage
            .into_iter()
            .map(|(account, usage)| Ok((account.id.to_string(), serde_json::to_value(usage)?)))
            .collect::<laravel::Result<_>>()?,
    ))
}

/// The owner's current month, read on their own clock.
fn current_month(user: &User) -> Period {
    let today = user.local_today();
    Period::new(today.first_of_month(), today.last_of_month())
}

/// The 30 days ending on the owner's today, both ends included.
fn last_thirty_days(user: &User) -> Period {
    let today = user.local_today();
    Period::new(today.saturating_sub(29.days()), today)
}

/// `PeriodComparator::toDateStrings()`.
fn date_strings(period: Period) -> Value {
    json!({ "from": period.from.date().to_string(), "to": period.to.date().to_string() })
}

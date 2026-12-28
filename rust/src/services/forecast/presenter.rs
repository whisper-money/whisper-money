//! `App\Services\Forecast\ForecastPresenter::present()`: the forecast of one account as its page
//! shows it (the warnings, the four figures, the chart and the plan) plus the projection input the
//! page recomputes from. Every included account is projected once, so each one's tab can say
//! whether it has a problem; `all` and `mine` show several accounts together instead (see
//! [`all_accounts`](super::all_accounts)).
//!
//! The month in progress is always shown, followed by the horizon. Without Pro only the next month
//! is: the months after it are listed by name, with nothing in them but how many hold a problem,
//! and the projection input stops at the end of the next month.

use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde::Serialize;
use serde_json::{Value, json};

use crate::enums::{AccountType, ForecastAlertLevel};
use crate::models::{Account, ForecastItem, User};
use crate::services::forecast::accounts::is_projection_only;
use crate::services::forecast::alerts;
use crate::services::forecast::all_accounts;
use crate::services::forecast::calendar::{horizon_end, month_key};
use crate::services::forecast::context::{ForecastContext, PAST_MONTHS, extend, lowest_point, period_end};
use crate::services::forecast::past;
use crate::services::forecast::plan::{self, ForecastPlan, PlanItem};
use crate::services::forecast::projector::ProjectedMonth;
use crate::services::forecast::rows;
use crate::services::forecast::simulation_verdict::{self, Verdict};
use crate::services::forecast::trend::BalanceTrend;

/// The `account` query value of the view of every account together.
pub const ALL_ACCOUNTS: &str = "all";

/// The `account` query value of the user's day-to-day money: every included account but the
/// projection-only ones, together.
pub const MY_ACCOUNTS: &str = "mine";

/// Which accounts the page shows: one, the day-to-day money together, or all of them together.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Scope {
    Account,
    Mine,
    All,
}

/// The page's `forecast`, `projectionInput` and `simulation` props.
#[derive(Clone, Debug, PartialEq)]
pub struct ForecastPage {
    pub forecast: Value,
    pub projection_input: Option<Value>,
    /// What the line being simulated does, if any.
    pub simulation: Option<Value>,
}

/// One pill per account, marked when it has a problem.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountTab {
    id: Uuid,
    name: String,
    r#type: AccountType,
    currency_code: String,
    projection_only: bool,
    trend: Option<BalanceTrend>,
    has_alert: bool,
}

/// A column of the plan.
#[derive(Serialize)]
pub struct MonthColumn {
    month: String,
    status: &'static str,
}

/// The page of `account` (`None` opens the day-to-day money; [`ALL_ACCOUNTS`] and [`MY_ACCOUNTS`]
/// show several accounts together) over the month in progress and `horizon` more.
///
/// With a simulation (the lines as it leaves them: the new one, or the one changed first) the whole
/// page is worked out with them, and `simulation` compares each account it moves with and without
/// it, says whether it improves the user's money and, when the view shows it, gives the line the
/// chart draws without it (`baseline`).
///
/// # Errors
///
/// Fails with a 404 when the account is not one the forecast includes, or when anything the page
/// reads can't be read.
pub async fn present(
    user: &User,
    space_id: Uuid,
    account: Option<&str>,
    horizon: i32,
    simulated: &[PlanItem],
) -> laravel::Result<ForecastPage> {
    let today = user.local_today();
    let is_pro = user.has_pro_plan().await?;
    let settings = plan::settings(user.id, space_id).await?;
    let included = plan::included(user.id, space_id, &settings).await?;
    let spending: Vec<Account> = included
        .iter()
        .filter(|account| !is_projection_only(account.r#type))
        .cloned()
        .collect();
    let scope = scope_of(account, spending.len(), spending.len() < included.len());
    let mut forecast = json!({
        "scope": scope,
        "today": today,
        "horizon": horizon,
        "isPro": is_pro,
        "accountChoices": plan::choices(user.id, space_id).await?,
    });

    if included.is_empty() {
        if scope == Scope::Account && account.is_some() {
            return Err(laravel::abort(404));
        }
        extend(&mut forecast, json!({ "account": null, "accounts": [] }));

        return Ok(ForecastPage {
            forecast,
            projection_input: None,
            simulation: None,
        });
    }

    let first_id = included[0].id;
    let context = ForecastContext::build(user, space_id, today, included.clone(), horizon, is_pro, simulated).await?;
    let simulation = match simulated.first() {
        Some(line) => {
            let without = ForecastContext::build(user, space_id, today, included.clone(), horizon, is_pro, &[]).await?;
            Some(Simulation::of(without, &context, &line.item).await?)
        }
        None => None,
    };

    if scope != Scope::Account {
        let shown = if scope == Scope::Mine {
            context.narrowed_to(spending)
        } else {
            context.clone()
        };
        extend(
            &mut forecast,
            json!({
                "currencyCode": user.currency_code,
                "account": null,
                "accounts": tabs(&context),
                "months": month_columns(&context, first_id),
            }),
        );
        extend(&mut forecast, all_accounts::present(&shown).await?);
        let simulation = match simulation {
            Some(simulation) => Some(simulation.over_total(&shown).await?),
            None => None,
        };

        return Ok(ForecastPage {
            forecast,
            simulation,
            projection_input: Some(projection_input(&context.plan, None, today, context.visible_count)),
        });
    }

    let candidates: Vec<&Account> = match account {
        None => spending.iter().chain(&included).collect(),
        Some(_) => included.iter().collect(),
    };
    let selected = (*selected_account(&candidates, account)?).clone();
    let visible = context.visible_months(selected.id);
    let alert = &context.alerts[&selected.id];
    let mut alert_json = serde_json::to_value(alert)?;
    extend(
        &mut alert_json,
        json!({
            "causes": crate::services::forecast::context::causes_of(&context.plan, selected.id, alert.month.as_deref()),
            "transfer": context.transfer_suggestion(&selected),
        }),
    );
    let past = past::for_accounts(user.id, space_id, &[&selected], today, PAST_MONTHS)
        .await?
        .remove(&selected.id)
        .unwrap_or_default();
    let months: Vec<String> = visible.iter().map(|month| month.month.clone()).collect();
    let plan_rows = rows::build(user.id, &context.plan, &selected, &months).await?;

    extend(
        &mut forecast,
        json!({
            "currencyCode": selected.currency_code,
            "account": context.account_summary(&selected),
            "accounts": tabs(&context),
            "months": month_columns(&context, selected.id),
            "projection": visible,
            "past": past,
            "alert": alert_json,
            "lockedAlertCount": (!is_pro).then(|| alerts::strong_count(context.locked_months(selected.id), context.threshold(selected.id))),
            "kpis": kpis(visible, context.projection_account(selected.id).opening_balance),
            "plan": plan_rows,
        }),
    );

    Ok(ForecastPage {
        forecast,
        simulation: simulation.map(|simulation| simulation.over_account(selected.id)),
        projection_input: Some(projection_input(
            &context.plan,
            Some(selected.id),
            today,
            context.visible_count,
        )),
    })
}

/// What the simulated line does to each account it moves (the one it leaves and, for a transfer
/// between the user's accounts, the one it reaches), month by month (`simulation()`).
struct Simulation {
    without: ForecastContext,
    moved: Vec<Uuid>,
    accounts: Vec<Value>,
    verdict: Verdict,
}

impl Simulation {
    async fn of(without: ForecastContext, with: &ForecastContext, line: &ForecastItem) -> laravel::Result<Self> {
        let verdict = simulation_verdict::judge(&without, with, line).await?;
        let mut moved = Vec::new();
        let mut accounts = Vec::new();
        for (id, role) in [(Some(line.account_id), "from"), (line.destination_account_id, "to")] {
            let Some(account) = with.included.iter().find(|account| Some(account.id) == id) else {
                continue;
            };
            let months = without
                .visible_months(account.id)
                .iter()
                .zip(with.visible_months(account.id));
            moved.push(account.id);
            accounts.push(json!({
                "id": account.id,
                "name": account.name,
                "currencyCode": account.currency_code,
                "role": role,
                "threshold": with.threshold(account.id),
                "months": months.map(|(before, after)| json!({
                    "month": after.month,
                    "before": before.close,
                    "after": after.close,
                    "beforeMin": before.min,
                    "afterMin": after.min,
                })).collect::<Vec<_>>(),
            }));
        }

        Ok(Self {
            without,
            moved,
            accounts,
            verdict,
        })
    }

    /// With the close of the account shown without the line, when the line moves it.
    fn over_account(self, id: Uuid) -> Value {
        let baseline = self
            .moved
            .contains(&id)
            .then(|| baseline_of(self.without.visible_months(id)));

        self.with_baseline(baseline)
    }

    /// With the total of the accounts the view counts without the line, when it moves any of them.
    async fn over_total(self, shown: &ForecastContext) -> laravel::Result<Value> {
        let is_shown = shown.included.iter().any(|account| self.moved.contains(&account.id));
        let baseline = if is_shown {
            let without = self.without.narrowed_to(shown.included.clone());
            Some(baseline_of(&all_accounts::total(&without).await?))
        } else {
            None
        };

        Ok(self.with_baseline(baseline))
    }

    fn with_baseline(self, baseline: Option<Value>) -> Value {
        json!({ "accounts": self.accounts, "verdict": self.verdict, "baseline": baseline })
    }
}

fn baseline_of(months: &[ProjectedMonth]) -> Value {
    months
        .iter()
        .map(|month| json!({ "month": month.month, "close": month.close }))
        .collect()
}

/// The forecast for readers without the page (`overview`): what the MCP's `get_forecast` answers
/// from.
pub struct ForecastOverview {
    pub today: Date,
    pub is_pro: bool,
    /// `None` when the forecast includes no account.
    pub context: Option<ForecastContext>,
    /// The accounts to show: every one included, or the one asked for.
    pub accounts: Vec<Account>,
    /// The accounts' total, when none was asked for ([`all_accounts::present`]).
    pub all: Option<Value>,
}

/// Every account the forecast includes, or `account` alone, over the months the user sees. `None`
/// when `account` is not one of them.
///
/// # Errors
///
/// Fails when the plan, the rates or the history can't be read.
pub async fn overview(
    user: &User,
    space_id: Uuid,
    account: Option<&str>,
    horizon: i32,
) -> laravel::Result<Option<ForecastOverview>> {
    let today = user.local_today();
    let is_pro = user.has_pro_plan().await?;
    let settings = plan::settings(user.id, space_id).await?;
    let included = plan::included(user.id, space_id, &settings).await?;
    let mut accounts = included.clone();
    if let Some(id) = account {
        accounts.retain(|account| account.id.to_string() == id);
        if accounts.is_empty() {
            return Ok(None);
        }
    }

    let context = if accounts.is_empty() {
        None
    } else {
        Some(ForecastContext::build(user, space_id, today, included, horizon, is_pro, &[]).await?)
    };
    let all = match &context {
        Some(context) if account.is_none() => Some(all_accounts::present(context).await?),
        _ => None,
    };

    Ok(Some(ForecastOverview {
        today,
        is_pro,
        context,
        accounts,
        all,
    }))
}

/// Which view the page shows. Asked for, `all`, `mine` (`all` in its place when no account is
/// day-to-day money) or one account. By default the day-to-day money: the only such account,
/// "Available money" when it leaves projection-only accounts out, else every account together;
/// the first account when all of them are projection only.
fn scope_of(account: Option<&str>, spending_count: usize, has_projection_only: bool) -> Scope {
    match account {
        Some(MY_ACCOUNTS) if spending_count > 0 => Scope::Mine,
        Some(MY_ACCOUNTS | ALL_ACCOUNTS) => Scope::All,
        Some(_) => Scope::Account,
        None if spending_count <= 1 => Scope::Account,
        None if has_projection_only => Scope::Mine,
        None => Scope::All,
    }
}

/// The account asked for or, when none is, the first one.
fn selected_account<'a>(candidates: &[&'a Account], account: Option<&str>) -> laravel::Result<&'a Account> {
    match account {
        None => candidates.first().copied().ok_or_else(|| laravel::abort(404)),
        Some(id) => candidates
            .iter()
            .find(|candidate| candidate.id.to_string() == id)
            .copied()
            .ok_or_else(|| laravel::abort(404)),
    }
}

fn tabs(context: &ForecastContext) -> Vec<AccountTab> {
    context
        .included
        .iter()
        .map(|account| AccountTab {
            id: account.id,
            name: account.name.clone(),
            r#type: account.r#type,
            currency_code: account.currency_code.clone(),
            projection_only: is_projection_only(account.r#type),
            trend: context.trend(account.id),
            has_alert: context.alerts[&account.id].level == Some(ForecastAlertLevel::Strong),
        })
        .collect()
}

/// The plan's columns: the month in progress, the months shown and, without Pro, the locked ones
/// by name only.
fn month_columns(context: &ForecastContext, account_id: Uuid) -> Vec<MonthColumn> {
    let visible = context
        .visible_months(account_id)
        .iter()
        .enumerate()
        .map(|(index, month)| MonthColumn {
            month: month.month.clone(),
            status: if index == 0 { "current" } else { "future" },
        });
    let locked = context.locked_months(account_id).iter().map(|month| MonthColumn {
        month: month.month.clone(),
        status: "locked",
    });

    visible.chain(locked).collect()
}

/// The four figures over the months shown: today's balance, the last month's close and its range,
/// the lowest point, and how much of the spend is concrete rather than estimated.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "a percentage, rounded as PHP does"
)]
fn kpis(months: &[ProjectedMonth], balance_today: i64) -> Value {
    let expenses: i64 = months.iter().map(|month| month.expenses).sum();
    let estimated: i64 = months.iter().map(|month| month.estimated).sum();
    let kpis = json!({
        "balanceToday": balance_today,
        "end": period_end(months),
        "lowest": lowest_point(months),
        "concreteShare": (expenses > 0).then(|| crate::support::money::round_half_away(100.0 * (expenses - estimated) as f64 / expenses as f64) as i64),
    });

    kpis
}

/// The engine's input over the months shown, in the shape `resources/js/lib/forecast/project.ts`
/// takes, the selected account first.
fn projection_input(plan: &ForecastPlan, account_id: Option<Uuid>, today: Date, months: usize) -> Value {
    let end = horizon_end(today, i32::try_from(months).expect("a few months"));
    let last_month = month_key(end);
    let selected = account_id.map(|id| id.to_string());
    let mut accounts: Vec<_> = plan.input.accounts.iter().collect();
    accounts.sort_by_key(|account| Some(&account.id) != selected.as_ref());

    json!({
        "accounts": accounts,
        "occurrences": plan.input.occurrences.iter().filter(|occurrence| occurrence.date <= end).collect::<Vec<_>>(),
        "estimates": plan.input.estimates.iter().filter(|estimate| estimate.month <= last_month).collect::<Vec<_>>(),
        "startDate": today,
        "horizonMonths": months,
    })
}

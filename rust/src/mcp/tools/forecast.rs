//! The forecast page's figures: every account it includes and their total, or one of them. Only for
//! users with the `Forecast` flag. Without Pro, only the month in progress and the next one, the
//! months the page shows.

use laravel::validation::invalid;
use serde_json::{Value, json};

use crate::enums::ForecastAlertLevel;
use crate::http::handlers::api_v1::enum_value;
use crate::http::handlers::api_v1::input::{Rule, Validator, int_value};
use crate::mcp::tool::{READ, Tool, ToolCall};
use crate::models::Account;
use crate::services::forecast::alerts;
use crate::services::forecast::context::{ForecastContext, causes_of, lowest_point, period_end};
use crate::services::forecast::presenter;
use crate::services::forecast::projector::ProjectedMonth;

const DEFAULT_HORIZON: i64 = 12;

// @parity mcp:tool:get_forecast
pub static FORECAST: Tool = Tool {
    name: "get_forecast",
    description: "Cash-flow forecast per account: each month's income, expenses, lowest balance and date, close and probable range, plus strong/soft low-balance alerts and their causes.",
    arguments: || {
        json!({
            "account": { "type": "string", "description": "Optional account id (from list_accounts) to return only that account. Default: every account the forecast includes, each in its own currency, plus all_accounts, their total in the user's currency." },
            "horizon": { "type": "integer", "enum": [3, 6, 12], "description": "Months ahead after the month in progress: 3, 6 or 12 (default 12). Without Pro only the next month is returned, whatever the horizon." },
            "space": { "type": "string", "description": "Optional space id; defaults to the personal space." },
        })
    },
    needs_forecast: true,
    respond: |call| Box::pin(forecast(call)),
    ..READ
};

async fn forecast(mut call: ToolCall) -> laravel::Result<Value> {
    Validator::new(&call.arguments)
        .field("account", &[Rule::Nullable, Rule::String])
        .field(
            "horizon",
            &[Rule::Nullable, Rule::Integer, Rule::OneOf(&["3", "6", "12"])],
        )
        .finish()?;
    let space = call.space().await?;
    let account = call.arguments.text("account");
    let horizon = call
        .arguments
        .get("horizon")
        .filter(|horizon| !horizon.is_null())
        .map_or(DEFAULT_HORIZON, int_value);

    let Some(overview) = presenter::overview(
        &call.user,
        space.id,
        account,
        i32::try_from(horizon).unwrap_or_default(),
    )
    .await?
    else {
        invalid!(account => format!(
            "Account {} is not one of yours the forecast includes in space {}. Call list_accounts to see valid ids.",
            account.unwrap_or_default(),
            space.id
        ));
    };
    let context = overview.context.as_ref();
    let accounts: Vec<Value> = context
        .map(|context| {
            overview
                .accounts
                .iter()
                .map(|account| account_forecast(context, account))
                .collect()
        })
        .unwrap_or_default();

    Ok(json!({
        "today": overview.today,
        "horizon": horizon,
        "plan": if overview.is_pro { "pro" } else { "free" },
        "months_shown": accounts
            .first()
            .and_then(|account| account["months"].as_array())
            .map_or(0, Vec::len),
        "all_accounts": context.zip(overview.all.as_ref()).map(|(context, all)| total_forecast(context, all)),
        "accounts": accounts,
    }))
}

/// `presentForecastAccount`: one account in its own currency.
fn account_forecast(context: &ForecastContext, account: &Account) -> Value {
    let months = context.visible_months(account.id);
    let threshold = context.threshold(account.id);
    let alert = &context.alerts[&account.id];
    let locked = (!context.is_pro).then(|| alerts::strong_count(context.locked_months(account.id), threshold));

    json!({
        "id": account.id,
        "name": account.name,
        "type": enum_value(account.r#type),
        "currency": account.currency_code,
        "alert_threshold": threshold,
        "summary": summary(&period_end(months), &lowest_point(months)),
        "alert": {
            "level": level(alert.level),
            "strong_month": alert.month,
            "strong_min": alert.min,
            "strong_min_date": alert.min_date,
            "soft_months": alert.soft_months,
            "locked_strong_month_count": locked,
        },
        "months": months
            .iter()
            .map(|month| account_month(context, account, month))
            .collect::<Vec<_>>(),
    })
}

/// `forecastMonth`: a month with its problem and, when it has one, the charges behind it.
fn account_month(context: &ForecastContext, account: &Account, month: &ProjectedMonth) -> Value {
    let problem = alerts::level_of(month, context.threshold(account.id));
    let causes = problem
        .map(|_| causes_of(&context.plan, account.id, Some(&month.month)))
        .unwrap_or_default();

    json!({
        "month": month.month,
        "income": month.income,
        "expenses": month.expenses,
        "estimated_expenses": month.estimated,
        "estimated_income": month.estimated_income,
        "transfers": month.transfers,
        "min": month.min,
        "min_date": month.min_date,
        "close": month.close,
        "band": month.band,
        "pessimistic_min": month.pessimistic_min,
        "alert_level": level(problem),
        "alert_causes": causes,
    })
}

fn level(level: Option<ForecastAlertLevel>) -> String {
    level.map_or_else(|| "ok".to_owned(), enum_value)
}

/// `presentForecastTotal`: every account added up in the user's currency, as "All accounts" shows
/// them.
fn total_forecast(context: &ForecastContext, all: &Value) -> Value {
    let months = all["projection"].as_array().map(Vec::as_slice).unwrap_or_default();
    let alert = &all["alert"];
    let transfer = &alert["transfer"];

    json!({
        "currency": context.user_currency,
        "balance_today": all["kpis"]["balanceToday"],
        "unconverted_currencies": all["unconvertedCurrencies"],
        "summary": summary(&all["kpis"]["end"], &lowest_of(months)),
        "alert": {
            "level": alert["level"],
            "account_id": alert["accountId"],
            "month": alert["month"],
            "min": alert["min"],
            "min_date": alert["minDate"],
            "soft_months": alert["softMonths"],
            "transfer": (!transfer.is_null()).then(|| json!({
                "from_account_id": transfer["fromAccountId"],
                "amount": transfer["amount"],
                "date": transfer["date"],
            })),
            "locked_strong_month_count": all["lockedAlertCount"],
        },
        "months": months.iter().map(|month| json!({
            "month": month["month"],
            "income": month["income"],
            "expenses": month["expenses"],
            "min": month["min"],
            "min_date": month["minDate"],
            "close": month["close"],
            "band": month["band"],
        })).collect::<Vec<_>>(),
    })
}

/// The lowest point of the total's months, the first of equals.
fn lowest_of(months: &[Value]) -> Value {
    months
        .iter()
        .min_by_key(|month| month["min"].as_i64())
        .cloned()
        .unwrap_or_default()
}

/// `forecastSummary`.
fn summary(end: &Value, lowest: &Value) -> Value {
    json!({
        "end_month": end["month"],
        "end_close": end["close"],
        "end_band": end["band"],
        "lowest_month": lowest["month"],
        "lowest_min": lowest["min"],
        "lowest_min_date": lowest["minDate"],
    })
}

//! What the accounts page draws on each account (its balance against last month's and a
//! twelve-month sparkline), and every account's balance over a period for the net worth chart.

use laravel::str::Uuid;
use laravel::time::Timestamp;
use laravel::time::civil::Date;
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::models::{Account, model_date};
use crate::services::balance_lookup::BalanceLookup;
use crate::services::exchange_rates::ExchangeRates;
use crate::services::period::Period;
use crate::support::dates::{
    add_months_overflowing, days_between, end_of_day, month_ends, unix_seconds, utc, year_month,
};

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AccountMetrics {
    current_balance: i64,
    previous_balance: i64,
    diff: i64,
    invested_amount: Option<i64>,
    history: Vec<Value>,
}

/// Each account's balance at the end of the last thirteen months up to the owner's `today`, in
/// the user's currency, keyed by account id: the current and previous month's, their difference,
/// the invested amount of an account that keeps one, and the history with `Jan` (this year's
/// months) or `Jan '25` labels. An archived account reads 0 from the moment it was archived.
///
/// With no accounts, it serializes as an empty list, not an object.
///
/// # Errors
///
/// Fails when the balances or the exchange rates can't be read.
pub async fn for_accounts(user_currency: &str, accounts: &[Account], today: Date) -> laravel::Result<Value> {
    let range_start = add_months_overflowing(today, -12).first_of_month();
    let lookup = BalanceLookup::for_month_ends(accounts, range_start, today, today).await?;
    let month_ends = month_ends(range_start, today);
    let mut rates = preloaded_rates(user_currency, accounts, &month_ends).await?;

    let mut metrics = Map::new();
    for account in accounts {
        let mut history = Vec::with_capacity(month_ends.len());
        for month_end in &month_ends {
            let balance = balance_at(&lookup, account, *month_end, utc(end_of_day(*month_end)));
            let mut point = json!({
                "date": month_label(*month_end, today.year()),
                "value": rates.convert(&account.currency_code, user_currency, balance, *month_end).await?,
            });
            if account.r#type.supports_invested_amount() {
                point["investedAmount"] = json!(invested_amount_at(
                    &lookup,
                    account,
                    *month_end,
                    utc(end_of_day(*month_end))
                ));
            }
            history.push(point);
        }

        let value = |point: Option<&Value>| point.and_then(|point| point["value"].as_i64()).unwrap_or(0);
        let current_balance = value(history.last());
        let previous_balance = value(history.len().checked_sub(2).and_then(|index| history.get(index)));
        let invested_amount = account
            .r#type
            .supports_invested_amount()
            .then(|| invested_amount_at(&lookup, account, today, utc(end_of_day(today))))
            .flatten();

        metrics.insert(
            account.id.to_string(),
            serde_json::to_value(AccountMetrics {
                current_balance,
                previous_balance,
                diff: current_balance - previous_balance,
                invested_amount,
                history,
            })?,
        );
    }

    Ok(if metrics.is_empty() {
        json!([])
    } else {
        Value::Object(metrics)
    })
}

/// Each account's balance at the end of every month of the period, in the user's currency, with its original amount
/// when it is kept in another one and, for an account that tracks one, its invested amount. The current invested amount
/// is read at the end of the owner's `today`.
///
/// With `unknown_as_null`, a month the account has no figure for (archived by then, or before
/// anything is known of it) reads `null` instead of a balance walked back across months nobody
/// recorded.
///
/// # Errors
///
/// Fails when the balances or the exchange rates can't be read.
pub async fn net_worth_evolution(
    user_currency: &str,
    accounts: &[Account],
    period: Period,
    today: Date,
    unknown_as_null: bool,
) -> laravel::Result<Value> {
    net_worth_evolution_with_lookup(user_currency, accounts, period, today, unknown_as_null)
        .await
        .map(|(evolution, _)| evolution)
}

/// As [`net_worth_evolution`], with the balances it was drawn from.
///
/// # Errors
///
/// Fails when the balances or the exchange rates can't be read.
pub async fn net_worth_evolution_with_lookup(
    user_currency: &str,
    accounts: &[Account],
    period: Period,
    today: Date,
    unknown_as_null: bool,
) -> laravel::Result<(Value, BalanceLookup)> {
    let loaded_to = if utc(end_of_day(today)) > period.ends_at() {
        today
    } else {
        period.to.date()
    };
    let mut lookup =
        BalanceLookup::for_month_ends(accounts, period.from.date().first_of_month(), loaded_to, today).await?;
    let month_ends = period.month_ends();
    let mut rates = preloaded_rates(user_currency, accounts, &month_ends).await?;

    let mut points = Vec::with_capacity(month_ends.len());
    for month_end in &month_ends {
        let at = period.day_end(*month_end);
        let mut point = Map::new();
        point.insert("month".into(), json!(year_month(*month_end)));
        point.insert("timestamp".into(), json!(unix_seconds(at)));

        for account in accounts {
            let known = balance_entries(
                &mut point,
                &mut lookup,
                account,
                *month_end,
                at,
                user_currency,
                unknown_as_null,
                &mut rates,
            )
            .await?;
            if account.r#type.supports_invested_amount() {
                let invested = known
                    .then(|| invested_amount_at(&lookup, account, *month_end, at))
                    .flatten();
                point.insert(format!("{}_invested", account.id), json!(invested));
            }
        }
        points.push(Value::Object(point));
    }

    let configs = keyed_by_id(accounts, |account| {
        let mut config = chart_config(account);
        config["banking_connection_id"] = json!(account.banking_connection_id);
        config["hidden_on_dashboard"] = json!(account.hidden_on_dashboard);
        config["archived_at"] = json!(account.archived_at.map(model_date::format));
        if let Some(loan_id) = account.linked_loan_account_id() {
            config["linked_loan_account_id"] = json!(loan_id);
        }
        if account.r#type.supports_invested_amount() {
            config["invested_amount"] = json!(invested_amount_at(&lookup, account, today, utc(end_of_day(today))));
        }
        config
    });

    let evolution = json!({ "data": points, "accounts": configs, "currency_code": user_currency });

    Ok((evolution, lookup))
}

/// As [`net_worth_evolution`], a point a day, without invested amounts. Each day is read at its
/// last instant, so an account archived during it already reads 0.
///
/// # Errors
///
/// Fails when the balances or the exchange rates can't be read.
pub async fn net_worth_daily_evolution(
    user_currency: &str,
    accounts: &[Account],
    period: Period,
    unknown_as_null: bool,
) -> laravel::Result<Value> {
    let ids: Vec<Uuid> = accounts.iter().map(|account| account.id).collect();
    let mut lookup = BalanceLookup::for_accounts(&ids, period.from.date(), period.to.date()).await?;
    let days = days_between(period.from.date(), period.last_whole_day());
    let mut rates = preloaded_rates(user_currency, accounts, &days).await?;

    let mut points = Vec::with_capacity(days.len());
    for day in &days {
        let mut point = Map::new();
        point.insert("date".into(), json!(day.to_string()));
        let at = period.day_end(*day);
        point.insert("timestamp".into(), json!(unix_seconds(at)));

        for account in accounts {
            balance_entries(
                &mut point,
                &mut lookup,
                account,
                *day,
                at,
                user_currency,
                unknown_as_null,
                &mut rates,
            )
            .await?;
        }
        points.push(Value::Object(point));
    }

    let configs = keyed_by_id(accounts, chart_config);

    Ok(json!({ "data": points, "accounts": configs, "currency_code": user_currency }))
}

/// Adds the account's balance on `day`, which ends at `at`, to a net worth point, in the user's currency, and its
/// original amount when it is kept in another one. Gives back whether the balance is known: with
/// `unknown_as_null`, an unknown one reads `null` and has no original.
#[allow(
    clippy::too_many_arguments,
    reason = "what one point is made of, plus the caches the points share"
)]
async fn balance_entries(
    point: &mut Map<String, Value>,
    lookup: &mut BalanceLookup,
    account: &Account,
    day: Date,
    at: Timestamp,
    user_currency: &str,
    unknown_as_null: bool,
    rates: &mut ExchangeRates,
) -> laravel::Result<bool> {
    let id = account.id.to_string();
    if unknown_as_null && (account.is_archived_on(at) || !lookup.has_history_on(account.id, day).await?) {
        point.insert(id, Value::Null);
        return Ok(false);
    }

    let original = balance_at(lookup, account, day, at);
    let converted = rates
        .convert(&account.currency_code, user_currency, original, day)
        .await?;
    point.insert(id.clone(), json!(converted));
    // The codes are compared case-sensitively here, unlike the conversion itself.
    if account.currency_code != user_currency {
        point.insert(
            format!("{id}_original"),
            json!({ "amount": original, "currency_code": account.currency_code }),
        );
    }

    Ok(true)
}

/// An archived account stops contributing from the moment it was archived; what came before keeps
/// the figures it always had.
fn balance_at(lookup: &BalanceLookup, account: &Account, day: Date, at: Timestamp) -> i64 {
    if account.is_archived_on(at) {
        return 0;
    }

    lookup.balance_at(account.id, day)
}

/// Dropped once the account is archived, so it can't contradict a zeroed balance.
fn invested_amount_at(lookup: &BalanceLookup, account: &Account, day: Date, at: Timestamp) -> Option<i64> {
    if account.is_archived_on(at) {
        return None;
    }

    lookup.invested_amount_at(account.id, day)
}

/// The rates of every date the user's currency is read on, when an account is kept in another one.
async fn preloaded_rates(user_currency: &str, accounts: &[Account], dates: &[Date]) -> laravel::Result<ExchangeRates> {
    let mut rates = ExchangeRates::default();
    if accounts
        .iter()
        .any(|account| !account.currency_code.eq_ignore_ascii_case(user_currency))
    {
        rates.preload(user_currency, dates).await?;
    }

    Ok(rates)
}

/// The accounts' entries keyed by id: an empty list when there are none.
fn keyed_by_id(accounts: &[Account], entry: impl Fn(&Account) -> Value) -> Value {
    if accounts.is_empty() {
        return json!([]);
    }

    Value::Object(
        accounts
            .iter()
            .map(|account| (account.id.to_string(), entry(account)))
            .collect(),
    )
}

/// What the chart's legend shows of an account, with its bank as the evolution loads it
/// (`bank:id,name,logo`).
fn chart_config(account: &Account) -> Value {
    json!({
        "id": account.id,
        "name": account.name,
        "type": account.r#type.as_str(),
        "currency_code": account.currency_code,
        "bank": bank_of(account),
    })
}

/// The account's bank as the evolution loads it, `bank:id,name,logo`.
fn bank_of(account: &Account) -> Value {
    account.bank.try_loaded().and_then(Option::as_ref).map_or(
        Value::Null,
        |bank| json!({ "id": bank.id, "name": bank.name, "logo": bank.logo }),
    )
}

fn month_label(day: Date, current_year: i16) -> String {
    let month = MONTHS[usize::try_from(day.month() - 1).unwrap_or_default()];
    if day.year() == current_year {
        return month.to_owned();
    }

    format!("{month} '{:02}", day.year().rem_euclid(100))
}

#[cfg(test)]
mod tests {
    use laravel::time::civil::date;

    use super::*;

    #[test]
    fn months_of_other_years_carry_the_year() {
        assert_eq!(month_label(date(2024, 5, 31), 2024), "May");
        assert_eq!(month_label(date(2023, 12, 31), 2024), "Dec '23");
    }
}

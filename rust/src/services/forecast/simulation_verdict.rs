//! `App\Services\Forecast\ForecastSimulationVerdict`: whether the line being simulated improves or
//! worsens the user's money, read from the forecast without it and with it over the months shown.
//! The signals, by priority:
//!
//! 1. The warnings: taking an account under its minimum, or further under it, worsens it whatever
//!    else it does; lifting one out of it improves it.
//! 2. How many months the accounts it moves that have a minimum spend under it, and their lowest
//!    point.
//! 3. The total of every account at the end of the months shown. A transfer between the user's
//!    accounts only moves it through the growth of the account it reaches.

use laravel::str::Uuid;
use serde::Serialize;

use crate::enums::ForecastAlertLevel;
use crate::models::{Account, ForecastItem};
use crate::services::forecast::alerts;
use crate::services::forecast::all_accounts;
use crate::services::forecast::context::ForecastContext;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Level {
    Improves,
    Worsens,
    Neutral,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Reason {
    Alert,
    Lowest,
    Growth,
    NetWorth,
    None,
}

/// What the line does to an account's warning, what most worth saying first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
enum Effect {
    Creates,
    Worsens,
    Fixes,
    Eases,
    /// A warning stays somewhere on the forecast.
    Unchanged,
    None,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AlertEffect {
    effect: Effect,
    account_id: Option<Uuid>,
    account_name: Option<String>,
    month: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LowestPoint {
    account_id: Uuid,
    account_name: String,
    currency_code: String,
    before: i64,
    after: i64,
    months_below_before: usize,
    months_below_after: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NetWorth {
    month: String,
    before: i64,
    after: i64,
    currency_code: String,
}

/// The verdict and the three signals it is read from.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Verdict {
    level: Level,
    reason: Reason,
    alert: AlertEffect,
    lowest: Option<LowestPoint>,
    net_worth: NetWorth,
}

/// # Errors
///
/// Fails when the rates the totals are converted at can't be read.
pub async fn judge(
    without: &ForecastContext,
    with: &ForecastContext,
    simulated: &ForecastItem,
) -> laravel::Result<Verdict> {
    let moved: Vec<&Account> = [Some(simulated.account_id), simulated.destination_account_id]
        .into_iter()
        .flatten()
        .filter_map(|id| with.included.iter().find(|account| account.id == id))
        .collect();
    let alert = alert_effect(without, with, &moved);
    let lowest = lowest_point(without, with, &moved);
    let net_worth = net_worth(without, with).await?;
    let is_internal = moved
        .iter()
        .any(|account| Some(account.id) == simulated.destination_account_id);
    let (level, reason) = verdict(
        alert.effect,
        lowest.as_ref(),
        net_worth.after - net_worth.before,
        is_internal,
    );

    Ok(Verdict {
        level,
        reason,
        alert,
        lowest,
        net_worth,
    })
}

fn verdict(alert: Effect, lowest: Option<&LowestPoint>, net_worth_change: i64, is_internal: bool) -> (Level, Reason) {
    match alert {
        Effect::Creates | Effect::Worsens => return (Level::Worsens, Reason::Alert),
        Effect::Fixes | Effect::Eases => return (Level::Improves, Reason::Alert),
        Effect::Unchanged | Effect::None => {}
    }

    if lowest.is_some_and(|point| point.months_below_after < point.months_below_before) {
        return (Level::Improves, Reason::Lowest);
    }
    if net_worth_change != 0 {
        let level = if net_worth_change > 0 {
            Level::Improves
        } else {
            Level::Worsens
        };

        return (level, if is_internal { Reason::Growth } else { Reason::NetWorth });
    }

    let lowers = lowest.is_some_and(|point| point.after < point.before);
    (Level::Neutral, if lowers { Reason::Lowest } else { Reason::None })
}

/// What the line does to the warnings: the worst it does to an account it moves, else whether a
/// warning stays somewhere on the forecast.
fn alert_effect(without: &ForecastContext, with: &ForecastContext, moved: &[&Account]) -> AlertEffect {
    let worst = moved
        .iter()
        .filter_map(|account| Some((effect_on(without, with, account.id)?, *account)))
        .min_by_key(|(effect, _)| *effect);
    if let Some((effect, account)) = worst {
        let short = if effect == Effect::Fixes { without } else { with };

        return AlertEffect {
            effect,
            account_id: Some(account.id),
            account_name: Some(account.name.clone()),
            month: first_month_below(short, account.id),
        };
    }

    let has_warning = with.alerts.keys().any(|id| is_short(with, *id));
    AlertEffect {
        effect: if has_warning { Effect::Unchanged } else { Effect::None },
        account_id: None,
        account_name: None,
        month: None,
    }
}

/// What the line does to one account's warning: takes it under its minimum, further under it, out
/// of it, less far under it (fewer months, or a higher lowest point), or nothing worth saying.
fn effect_on(without: &ForecastContext, with: &ForecastContext, id: Uuid) -> Option<Effect> {
    let was_short = is_short(without, id);
    if !is_short(with, id) {
        return was_short.then_some(Effect::Fixes);
    }
    if !was_short {
        return Some(Effect::Creates);
    }

    let (months_before, months_after) = (months_below(without, id), months_below(with, id));
    let (min_before, min_after) = (without.alerts[&id].min, with.alerts[&id].min);
    if months_after > months_before || min_after < min_before {
        return Some(Effect::Worsens);
    }

    (months_after < months_before || min_after > min_before).then_some(Effect::Eases)
}

/// The lowest point over the months shown of the account with a minimum the line lowers the most
/// (or raises the least), without it and with it.
fn lowest_point(without: &ForecastContext, with: &ForecastContext, moved: &[&Account]) -> Option<LowestPoint> {
    let lowest = |context: &ForecastContext, id| {
        let months = context.visible_months(id).iter();
        months.map(|month| month.min).min().unwrap_or(0)
    };

    moved
        .iter()
        .filter(|account| with.threshold(account.id).is_some())
        .map(|account| LowestPoint {
            account_id: account.id,
            account_name: account.name.clone(),
            currency_code: account.currency_code.clone(),
            before: lowest(without, account.id),
            after: lowest(with, account.id),
            months_below_before: months_below(without, account.id),
            months_below_after: months_below(with, account.id),
        })
        .min_by_key(|point| point.after - point.before)
}

/// The total of every account at the end of the months shown, in the user's currency; nothing to
/// compare when no account's currency has a rate today.
async fn net_worth(without: &ForecastContext, with: &ForecastContext) -> laravel::Result<NetWorth> {
    let before = all_accounts::total(without).await?;
    let after = all_accounts::total(with).await?;

    Ok(NetWorth {
        month: after.last().map(|month| month.month.clone()).unwrap_or_default(),
        before: before.last().map_or(0, |month| month.close),
        after: after.last().map_or(0, |month| month.close),
        currency_code: with.user_currency.clone(),
    })
}

/// The first month shown the account ends up under its minimum.
fn first_month_below(context: &ForecastContext, id: Uuid) -> Option<String> {
    context
        .visible_months(id)
        .iter()
        .find(|month| alerts::level_of(month, context.threshold(id)) == Some(ForecastAlertLevel::Strong))
        .map(|month| month.month.clone())
}

fn months_below(context: &ForecastContext, id: Uuid) -> usize {
    alerts::strong_count(context.visible_months(id), context.threshold(id))
}

fn is_short(context: &ForecastContext, id: Uuid) -> bool {
    context.alerts[&id].level == Some(ForecastAlertLevel::Strong)
}

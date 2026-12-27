//! `App\Services\Forecast\ForecastAlertService`: keeps a user's stored forecast alerts in step with
//! their forecast, and tells them about the new ones.
//!
//! Each space's forecast is projected and evaluated; a problem found for the first time is stored
//! with `first_seen_at`, one already stored follows its level, and one no longer found is resolved.
//! A problem that comes back after being resolved for a week starts over as a new alert, so it is
//! told about again; one that comes back sooner reopens as it was. Running it again with nothing
//! changed changes nothing.
//!
//! Only what the user can see on the forecast page counts: the month in progress and the twelve
//! after it with Pro, and without it the month in progress and the next one.

use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;

use laravel::db;
use laravel::model::{create, update};
use laravel::str::Uuid;
use laravel::time::civil::Date;
use laravel::time::{Timestamp, ToSpan};

use crate::enums::{AccountType, ForecastAlertLevel};
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, ForecastAlert, User};
use crate::services::forecast::alert_notifier;
use crate::services::forecast::alerts::{self, ForecastAlertFinding};
use crate::services::forecast::audience;
use crate::services::forecast::calendar::month_from_key;
use crate::services::forecast::context::causes_of;
use crate::services::forecast::plan::{self, ForecastPlan};
use crate::services::forecast::projector::{AccountProjection, project};
use crate::support::ordered_uuid::ordered_uuid7;

/// The months a user without Pro sees on the forecast page: the month in progress and the next.
const FREE_MONTHS: i32 = 2;

/// The month in progress and the twelve after it, as the page shows Pro.
const PRO_MONTHS: i32 = 13;

/// A problem that comes back within this many hours (a week) of going away is the same problem
/// flickering (a payment a few days late, a sync that lags): it reopens without being told again.
const REOPEN_GRACE_HOURS: i64 = 7 * 24;

/// How many months, the one in progress first, the user's alerts cover (`monthsFor()`).
///
/// # Errors
///
/// Fails when the subscription can't be read.
pub async fn months_for(user: &User) -> laravel::Result<i32> {
    Ok(if user.has_pro_plan().await? {
        PRO_MONTHS
    } else {
        FREE_MONTHS
    })
}

/// What a finding is stored under, with the space it was found in.
struct Found {
    space_id: Uuid,
    finding: ForecastAlertFinding,
}

/// Brings the user's stored alerts up to date with their forecast and tells them about the new
/// strong ones (`refresh()`).
///
/// # Errors
///
/// Fails when the forecast can't be read, the alerts can't be written or the user can't be told.
pub async fn refresh(user: &User) -> laravel::Result<()> {
    // Without a line there is nothing the user planned to warn them about, and projecting them
    // every hour would cost for nothing.
    if !audience::has_lines(user.id).await? {
        return resolve_all(user).await;
    }

    let found = findings(user).await?;
    store(user, &found).await?;
    let findings: HashMap<String, ForecastAlertFinding> =
        found.into_iter().map(|(key, found)| (key, found.finding)).collect();

    alert_notifier::notify_new(user, &findings).await
}

/// Resolves every open alert of the user, for when nothing is forecast any more.
async fn resolve_all(user: &User) -> laravel::Result<()> {
    update!(ForecastAlert::query().filter(ForecastAlert::user_id.eq(user.id) & ForecastAlert::resolved_at.is_null()) {
        resolved_at: Some(whole_seconds_now()),
    })
    .await?;

    Ok(())
}

/// The current instant as MySQL keeps it in a `timestamp` column: whole seconds.
pub(crate) fn whole_seconds_now() -> Timestamp {
    Timestamp::from_second(laravel::now().timestamp().as_second()).expect("a current instant")
}

/// What each key was found as, in the order found. A later space overwrites a finding of the same
/// key in place, as a PHP array does.
async fn findings(user: &User) -> laravel::Result<IndexMap<String, Found>> {
    let months = months_for(user).await?;
    let today = user.local_today();
    let mut found: IndexMap<String, Found> = IndexMap::new();

    for space_id in plan::space_ids(user.id).await? {
        let plan = Box::pin(plan::build(user, space_id, None, months, today)).await?;
        let projection = project(&plan.input);

        for finding in evaluate(&projection.accounts, &plan).await? {
            found.insert(finding.key(), Found { space_id, finding });
        }
    }

    Ok(found)
}

/// Each projected account's problem months, by the one rule the forecast page also warns by.
async fn evaluate(accounts: &[AccountProjection], plan: &ForecastPlan) -> laravel::Result<Vec<ForecastAlertFinding>> {
    let ids: Vec<Uuid> = accounts
        .iter()
        .filter_map(|account| account.account_id.parse().ok())
        .collect();
    let types: HashMap<Uuid, AccountType> = Account::query()
        .filter(Account::id.is_in(ids) & Account::not_deleted())
        .get()
        .await?
        .into_iter()
        .map(|account| (account.id, account.r#type))
        .collect();
    let mut findings = Vec::new();

    for account in accounts {
        let Ok(account_id) = account.account_id.parse::<Uuid>() else {
            continue;
        };
        let threshold = types
            .get(&account_id)
            .and_then(|account_type| alerts::threshold(*account_type, account.minimum_balance));

        for month in &account.months {
            let Some(level) = alerts::level_of(month, threshold) else {
                continue;
            };
            let key = month.month.clone();
            findings.push(if level == ForecastAlertLevel::Soft {
                // Still at or above zero at its lowest: it is the wanted minimum the balance falls
                // under, not zero.
                ForecastAlertFinding::soft(account_id, key, month.pessimistic_min >= 0)
            } else {
                ForecastAlertFinding::strong(
                    account_id,
                    month.min >= 0,
                    month.min,
                    month.min_date,
                    causes_of(plan, account_id, Some(&key)),
                    key,
                )
            });
        }
    }

    Ok(findings)
}

async fn store(user: &User, found: &IndexMap<String, Found>) -> laravel::Result<()> {
    let now = whole_seconds_now();
    let stored: HashMap<String, ForecastAlert> = ForecastAlert::query()
        .filter(ForecastAlert::user_id.eq(user.id))
        .get()
        .await?
        .into_iter()
        .map(|alert| (alert.key(), alert))
        .collect();

    for (key, found) in found {
        upsert(stored.get(key), user, found, now).await?;
    }

    let keys: HashSet<&String> = found.keys().collect();
    let gone: Vec<Uuid> = stored
        .iter()
        .filter(|(key, alert)| alert.resolved_at.is_none() && !keys.contains(key))
        .map(|(_, alert)| alert.id)
        .collect();
    if !gone.is_empty() {
        update!(ForecastAlert::query().filter(ForecastAlert::id.is_in(gone)) {
            resolved_at: Some(now),
        })
        .await?;
    }

    Ok(())
}

async fn upsert(alert: Option<&ForecastAlert>, user: &User, found: &Found, now: Timestamp) -> laravel::Result<()> {
    let finding = &found.finding;
    let Some(alert) = alert else {
        return insert(user, found, now).await;
    };
    let mut alert = alert.clone();
    let (lowest_balance, lowest_on, causes) = finding.details();
    // A problem that came back after more than the grace is a new one: seen now, to be told
    // about again, and not one the user asked to be reminded of later.
    let is_new = alert.resolved_at.is_some() && !is_flicker(&alert, laravel::now().timestamp());
    let (first_seen_at, notified_at, snoozed_until) = if is_new {
        (now, None, None)
    } else {
        (alert.first_seen_at, alert.notified_at, alert.snoozed_until)
    };

    // Saved only when something changed: with nothing changed a run writes nothing.
    update!(alert {
        level: finding.level,
        first_seen_at,
        notified_at,
        resolved_at: None,
        snoozed_until,
        lowest_balance,
        lowest_on,
        causes,
    })
    .await?;

    Ok(())
}

fn is_flicker(alert: &ForecastAlert, now: Timestamp) -> bool {
    let earliest = now.checked_sub(REOPEN_GRACE_HOURS.hours()).unwrap_or(Timestamp::MIN);

    alert.resolved_at.is_some_and(|resolved_at| resolved_at >= earliest)
}

async fn insert(user: &User, found: &Found, now: Timestamp) -> laravel::Result<()> {
    let finding = &found.finding;
    let month = month_from_key(&finding.month);
    let (lowest_balance, lowest_on, causes) = finding.details();
    let created = create!(ForecastAlert {
        // In creation order, as PHP's: the bell, the email and the dashboard list a month's
        // alerts in the order `orderBy('month')` leaves them, which is by key.
        id: ordered_uuid7(),
        user_id: user.id,
        space_id: Some(found.space_id),
        account_id: finding.account_id,
        month,
        level: finding.level,
        first_seen_at: now,
        snoozed_until: snooze_covering(finding).await?,
        lowest_balance,
        lowest_on,
        causes,
    })
    .await;

    // `createOrFirst()`: a concurrent run stored it first, and what it stored stands.
    match created {
        Ok(_) => Ok(()),
        Err(error) if db::is_unique_violation(&error) => Ok(()),
        Err(error) => Err(error),
    }
}

/// The snooze the account's problem is under from an earlier month on, if any: a month that turns
/// short after the user asked to be reminded later is the same problem, and stays put away with
/// it.
async fn snooze_covering(finding: &ForecastAlertFinding) -> laravel::Result<Option<Date>> {
    let first_of_month = month_from_key(&finding.month);

    ForecastAlert::query()
        .filter(
            ForecastAlert::account_id.eq(finding.account_id)
                & ForecastAlert::resolved_at.is_null()
                & ForecastAlert::month.lt(first_of_month)
                & ForecastAlert::snoozed_until.gt(laravel::now().date()),
        )
        .max(ForecastAlert::snoozed_until)
        .await
}

//! `App\Services\Forecast\ForecastLineWriter`: the lines the review adds, from the yearly
//! suggestions the user accepts and the payments they type in.

use std::collections::{HashMap, HashSet};

use laravel::model::create;
use laravel::str::Uuid;
use laravel::time::ToSpan;
use laravel::time::civil::Date;

use crate::enums::{ForecastConfidence, ForecastFrequency, ForecastItemKind, ForecastItemSource, ForecastMatchedBy};
use crate::models::concerns::SoftDeletes;
use crate::models::{ForecastItem, ForecastItemVersion, ForecastMatch, Transaction, User};
use crate::services::forecast::calendar::{add_months, next_date_in};
use crate::services::forecast::item_writer::tolerance_of;
use crate::services::forecast::match_rules;
use crate::services::forecast::occurrences::{self, ExpandableItem, Occurrence};
use crate::services::forecast::suggestions::{self, ForecastCandidate};

/// How far from a charge the occurrences it could pay are read.
const PAIRING_DAYS: i64 = 45;
const DATE_WINDOW_DAYS: u16 = 3;
/// How many days before its first charge a line may start, for a charge paid early.
const EARLY_DAYS: i64 = 7;
const MANUAL_WINDOW_DAYS: u16 = 7;
const MANUAL_TOLERANCE_SHARE: f64 = 0.10;

/// A line from suggestions the user accepted: it starts as far back as its first charge reaches,
/// so the charges it stands on are paired with its occurrences (`fromCandidates()`).
///
/// # Errors
///
/// Fails when the rows can't be read or written.
pub async fn from_candidates(
    user: &User,
    space_id: Uuid,
    candidates: &[ForecastCandidate],
) -> laravel::Result<ForecastItem> {
    let Some(primary) = primary_of(candidates) else {
        return Err(laravel::abort(500));
    };
    let ids: Vec<Uuid> = candidates
        .iter()
        .flat_map(|candidate| candidate.transaction_ids.clone())
        .collect();
    let samples: HashMap<Uuid, Transaction> = Transaction::query()
        .filter(Transaction::id.is_in(ids) & Transaction::not_deleted())
        .order_by(Transaction::id)
        .get()
        .await?
        .into_iter()
        .map(|sample| (sample.id, sample))
        .collect();
    let anchor = anchor_before(primary, &samples);
    let sources: Vec<(Option<&str>, &str)> = candidates
        .iter()
        .map(|candidate| (candidate.fingerprint.as_deref(), field_of(candidate, &samples)))
        .collect();
    let item = create!(ForecastItem {
        user_id: user.id,
        space_id: Some(space_id),
        account_id: primary.account_id,
        destination_account_id: primary.destination_account_id,
        destination_external: primary.destination_account_id.is_none() && primary.destination_unknown,
        category_id: primary.category_id,
        name: name_of(&primary.name),
        kind: ForecastItemKind::for_frequency(primary.frequency),
        frequency: primary.frequency,
        anchor_date: anchor,
        source: ForecastItemSource::Manual,
        confidence: primary.confidence,
        match_rules_json: match_rules::for_fingerprints(&sources),
        date_window_days: DATE_WINDOW_DAYS,
        amount_tolerance: tolerance(candidates),
        fingerprint: Some(primary.identity()),
    })
    .await?;
    create!(ForecastItemVersion {
        forecast_item_id: item.id,
        effective_from: anchor,
        amount: candidates.iter().map(|candidate| candidate.amount).sum::<i64>(),
    })
    .await?;
    pair_charges(&item, &samples).await?;

    Ok(item)
}

/// A line the user typed in, planned from the next day that falls in `month` (`manual()`).
///
/// # Errors
///
/// Fails when the rows can't be written.
pub async fn manual(
    user: &User,
    space_id: Uuid,
    account_id: Uuid,
    name: &str,
    amount: i64,
    month: i8,
    frequency: ForecastFrequency,
) -> laravel::Result<ForecastItem> {
    let anchor = next_date_in(user.local_today(), month);
    let tolerance = tolerance_of(amount, MANUAL_TOLERANCE_SHARE);
    let item = create!(ForecastItem {
        user_id: user.id,
        space_id: Some(space_id),
        account_id: account_id,
        name: name_of(name),
        kind: ForecastItemKind::for_frequency(frequency),
        frequency: frequency,
        anchor_date: anchor,
        source: ForecastItemSource::Manual,
        confidence: ForecastConfidence::High,
        date_window_days: MANUAL_WINDOW_DAYS,
        amount_tolerance: tolerance,
    })
    .await?;
    create!(ForecastItemVersion {
        forecast_item_id: item.id,
        effective_from: anchor,
        amount: amount,
    })
    .await?;

    Ok(item)
}

/// Whether the charge's fingerprint comes from its creditor rather than its description.
fn field_of(candidate: &ForecastCandidate, samples: &HashMap<Uuid, Transaction>) -> &'static str {
    let sample = candidate.transaction_ids.last().and_then(|id| samples.get(id));

    if sample.is_some_and(|sample| {
        Some(suggestions::fingerprint(None, sample.creditor_name.as_deref())) == candidate.fingerprint
    }) {
        "creditor_name"
    } else {
        "description"
    }
}

/// The candidate with the largest amount; the first of equals.
fn primary_of(candidates: &[ForecastCandidate]) -> Option<&ForecastCandidate> {
    candidates.iter().reduce(|largest, candidate| {
        if candidate.amount.abs() > largest.amount.abs() {
            candidate
        } else {
            largest
        }
    })
}

/// The line's own spread, plus for a line of several payments what the smaller ones add.
fn tolerance(candidates: &[ForecastCandidate]) -> i64 {
    let parts: Vec<i64> = candidates.iter().map(|candidate| candidate.amount.abs()).collect();
    let own: i64 = candidates.iter().map(|candidate| candidate.amount_tolerance).sum();

    if candidates.len() == 1 {
        own
    } else {
        own + parts.iter().sum::<i64>() - parts.iter().min().copied().unwrap_or(0)
    }
}

/// The name, trimmed and cut to the column (`name()`).
fn name_of(name: &str) -> String {
    name.trim().chars().take(255).collect()
}

/// The date the schedule starts on: as many periods before the next charge as keep it within a
/// week of the first one seen, on the charge's day of the month where the month has it.
fn anchor_before(candidate: &ForecastCandidate, samples: &HashMap<Uuid, Transaction>) -> Date {
    let Some(step) = candidate.frequency.months() else {
        return candidate.next_date;
    };
    let first = candidate
        .transaction_ids
        .first()
        .and_then(|id| samples.get(id))
        .map_or(candidate.last_charged_on, |sample| sample.transaction_date);
    let from = first.saturating_sub(EARLY_DAYS.days());
    let mut periods = 0;
    while add_months(candidate.next_date, -(periods + 1) * step) >= from {
        periods += 1;
    }

    // Twelve periods back always reach a month with 31 days, or the same month.
    for extra in 0..12 {
        let date = add_months(candidate.next_date, -(periods + extra) * step);
        if date.day() >= candidate.anchor_day {
            return date;
        }
    }

    add_months(candidate.next_date, -periods * step)
}

/// Pairs each charge the line stands on with the nearest occurrence, as the user's own pairing.
async fn pair_charges(item: &ForecastItem, charges: &HashMap<Uuid, Transaction>) -> laravel::Result<()> {
    let (Some(first), Some(last)) = (
        charges.values().map(|charge| charge.transaction_date).min(),
        charges.values().map(|charge| charge.transaction_date).max(),
    ) else {
        return Ok(());
    };
    let occurrences = occurrences::expand(
        [&ExpandableItem::load(item.id).await?],
        first.saturating_sub(PAIRING_DAYS.days()),
        last.saturating_add(PAIRING_DAYS.days()),
    );
    let paired: HashSet<Uuid> = ForecastMatch::query()
        .filter(ForecastMatch::transaction_id.is_in(charges.keys().copied().collect::<Vec<_>>()))
        .pluck(ForecastMatch::transaction_id)
        .await?
        .into_iter()
        .collect();
    let mut ordered: Vec<&Transaction> = charges.values().collect();
    ordered.sort_by_key(|charge| charge.id);

    for charge in ordered {
        if let Some(occurrence) = nearest(&occurrences, charge.transaction_date)
            && !paired.contains(&charge.id)
        {
            create!(ForecastMatch {
                forecast_item_id: item.id,
                occurrence_date: occurrence.occurrence_date,
                transaction_id: charge.id,
                matched_by: ForecastMatchedBy::User,
                deviation: charge.amount - occurrence.amount,
            })
            .await?;
        }
    }

    Ok(())
}

/// The occurrence expected nearest to the date; the earliest of equals.
fn nearest(occurrences: &[Occurrence], date: Date) -> Option<&Occurrence> {
    occurrences
        .iter()
        .min_by_key(|occurrence| (occurrence.date - date).get_days().abs())
}

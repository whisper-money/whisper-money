//! `App\Services\Forecast\ForecastItemWriter` and `Data\NewForecastLine`: the concrete lines of
//! the forecast being added, changed for one occurrence or from one on, and stopped.

use laravel::db;
use laravel::model::{FoundOrCreated, create, update};
use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde_json::Value;

use crate::enums::{ForecastConfidence, ForecastFrequency, ForecastItemKind, ForecastItemSource};
use crate::models::{ForecastItem, ForecastItemOverride, ForecastItemVersion, ForecastMatch, User};
use crate::services::forecast::calendar::{month_start, on_day, previous_day};
use crate::services::forecast::match_rules;
use crate::services::forecast::occurrences::{self, ExpandableItem};
use crate::services::forecast::suggestions::ForecastCandidate;
use crate::support::dates::now_seconds;
use crate::support::money::php_round;

/// The share of its amount a line's tolerance is by default.
const DEFAULT_TOLERANCE: f64 = 0.05;

/// A line to add (`Data\NewForecastLine`).
#[derive(Clone, Debug)]
pub struct NewForecastLine {
    pub account_id: Uuid,
    pub name: String,
    pub amount: i64,
    pub frequency: ForecastFrequency,
    pub anchor_date: Date,
    pub ends_on: Option<Date>,
    pub category_id: Option<Uuid>,
    pub destination_account_id: Option<Uuid>,
    pub destination_external: bool,
    pub source: ForecastItemSource,
    pub fingerprint: Option<String>,
    pub amount_tolerance: Option<i64>,
    pub match_rules: Option<Value>,
}

impl NewForecastLine {
    /// A manual line with nothing but what every line has.
    #[must_use]
    pub const fn new(
        account_id: Uuid,
        name: String,
        amount: i64,
        frequency: ForecastFrequency,
        anchor_date: Date,
    ) -> Self {
        Self {
            account_id,
            name,
            amount,
            frequency,
            anchor_date,
            ends_on: None,
            category_id: None,
            destination_account_id: None,
            destination_external: false,
            source: ForecastItemSource::Manual,
            fingerprint: None,
            amount_tolerance: None,
            match_rules: None,
        }
    }

    /// The line a suggestion would become, detected (`fromCandidate()`).
    #[must_use]
    pub fn from_candidate(candidate: &ForecastCandidate) -> Self {
        Self {
            ends_on: None,
            category_id: candidate.category_id,
            destination_account_id: candidate.destination_account_id,
            destination_external: candidate.destination_unknown,
            source: ForecastItemSource::Detected,
            fingerprint: candidate.fingerprint.clone(),
            amount_tolerance: Some(candidate.amount_tolerance),
            ..Self::new(
                candidate.account_id,
                candidate.name.clone(),
                candidate.amount,
                candidate.frequency,
                candidate.next_date,
            )
        }
    }

    #[must_use]
    pub const fn is_transfer(&self) -> bool {
        self.destination_account_id.is_some() || self.destination_external
    }
}

/// `round(abs($amount) * $share)`: how far a payment may stray from a line's amount.
#[must_use]
pub fn tolerance_of(amount: i64, share: f64) -> i64 {
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        reason = "a minor-unit amount scaled in floats, as PHP does"
    )]
    let tolerance = php_round(amount.abs() as f64 * share) as i64;

    tolerance
}

/// Adds a line and its first amount (`create()`).
///
/// # Errors
///
/// Fails when the rows can't be written.
pub async fn create(user: &User, space_id: Uuid, line: NewForecastLine) -> laravel::Result<ForecastItem> {
    let match_rules = line.match_rules.clone().or_else(|| {
        if line.is_transfer() {
            None
        } else {
            match_rules::for_name(&line.name)
        }
    });
    let tolerance = line
        .amount_tolerance
        .unwrap_or_else(|| tolerance_of(line.amount, DEFAULT_TOLERANCE));

    db::transaction(async |_| {
        let item = create!(ForecastItem {
            user_id: user.id,
            space_id: Some(space_id),
            account_id: line.account_id,
            destination_account_id: line.destination_account_id,
            destination_external: line.destination_account_id.is_none() && line.destination_external,
            category_id: line.category_id,
            name: line.name.clone(),
            kind: ForecastItemKind::for_frequency(line.frequency),
            frequency: line.frequency,
            anchor_date: line.anchor_date,
            ends_on: line.ends_on,
            source: line.source,
            confidence: ForecastConfidence::High,
            match_rules_json: match_rules.clone(),
            amount_tolerance: tolerance,
            fingerprint: line.fingerprint.clone(),
        })
        .await?;
        create!(ForecastItemVersion {
            forecast_item_id: item.id,
            effective_from: line.anchor_date,
            amount: line.amount,
        })
        .await?;

        Ok(item)
    })
    .await
}

/// Changes the occurrence scheduled on `occurrence_date` alone: another amount, or another day
/// (`changeOccurrence()`). A move to its own date puts it back.
///
/// # Errors
///
/// Fails when the override can't be written.
pub async fn change_occurrence(
    item: &ForecastItem,
    occurrence_date: Date,
    amount: Option<i64>,
    moved_to: Option<Date>,
) -> laravel::Result<()> {
    let moved_to = |kept: Option<Date>| {
        if moved_to == Some(occurrence_date) {
            None
        } else {
            moved_to.or(kept)
        }
    };

    let stored = ForecastItemOverride::first_or_create(
        ForecastItemOverride::forecast_item_id.eq(item.id) & ForecastItemOverride::occurrence_date.eq(occurrence_date),
        create!(ForecastItemOverride {
            amount: amount,
            moved_to: moved_to(None),
            skipped: false,
            ..
        }),
    )
    .found_or_created()
    .await?;
    if let FoundOrCreated::Found(mut row) = stored {
        let (amount, moved_to) = (amount.or(row.amount), moved_to(row.moved_to));
        update!(row {
            amount: amount,
            moved_to: moved_to,
            skipped: false
        })
        .await?;
    }

    Ok(())
}

/// Changes the line from the occurrence scheduled on `occurrence_date` on: another amount, another
/// repetition, another day of the month (`changeFromHere()`). A schedule that changes after
/// occurrences were kept ends the line the day before and carries on as a new one.
///
/// # Errors
///
/// Fails when the rows can't be written.
pub async fn change_from_here(
    user: &User,
    item: ForecastItem,
    occurrence_date: Date,
    amount: Option<i64>,
    frequency: Option<ForecastFrequency>,
    day: Option<i8>,
) -> laravel::Result<ForecastItem> {
    db::transaction(async |_| {
        let anchor = day.map_or(occurrence_date, |day| on_day(occurrence_date, day));
        let frequency = frequency.unwrap_or(item.frequency);
        let mut item = item;
        if frequency != item.frequency || anchor != occurrence_date {
            item = reschedule(user, item, occurrence_date, anchor, frequency).await?;
        }
        if let Some(amount) = amount {
            ForecastItemVersion::query()
                .filter(
                    ForecastItemVersion::forecast_item_id.eq(item.id) & ForecastItemVersion::effective_from.gt(anchor),
                )
                .delete()
                .await?;
            if Some(amount) != amount_on(item.id, anchor).await? {
                ForecastItemVersion::update_or_create(
                    ForecastItemVersion::forecast_item_id.eq(item.id) & ForecastItemVersion::effective_from.eq(anchor),
                    create!(ForecastItemVersion { amount: amount, .. }),
                )
                .await?;
            }
        }

        Ok(item)
    })
    .await
}

/// Stops forecasting the line (`archive()`).
///
/// # Errors
///
/// Fails when the line can't be written.
pub async fn archive(item: &mut ForecastItem) -> laravel::Result<()> {
    update!(item {
        archived_at: Some(now_seconds()?)
    })
    .await
}

/// The new schedule from `occurrence_date` on: in place when the line has nothing before it,
/// else the line ends the day before and a copy carries on (`reschedule()`).
async fn reschedule(
    user: &User,
    mut item: ForecastItem,
    occurrence_date: Date,
    anchor: Date,
    frequency: ForecastFrequency,
) -> laravel::Result<ForecastItem> {
    let kind = ForecastItemKind::for_frequency(frequency);
    let item_id = item.id;
    let later_overrides = || {
        ForecastItemOverride::query().filter(
            ForecastItemOverride::forecast_item_id.eq(item_id)
                & ForecastItemOverride::occurrence_date.ge(occurrence_date),
        )
    };

    if !has_occurrences_before(user, &item, occurrence_date).await? {
        later_overrides().delete().await?;
        update!(item {
            anchor_date: anchor,
            frequency: frequency,
            kind: kind
        })
        .await?;

        return Ok(item);
    }

    let amount = amount_on(item.id, occurrence_date)
        .await?
        .ok_or_else(|| laravel::abort(500))?;
    let successor = create!(ForecastItem {
        user_id: item.user_id,
        space_id: item.space_id,
        account_id: item.account_id,
        destination_account_id: item.destination_account_id,
        destination_external: item.destination_external,
        category_id: item.category_id,
        name: item.name.clone(),
        kind: kind,
        frequency: frequency,
        anchor_date: anchor,
        ends_on: item.ends_on,
        source: ForecastItemSource::Manual,
        confidence: item.confidence,
        match_rules_json: item.match_rules_json.clone(),
        date_window_days: item.date_window_days,
        amount_tolerance: item.amount_tolerance,
        fingerprint: item.fingerprint.clone(),
    })
    .await?;
    create!(ForecastItemVersion {
        forecast_item_id: successor.id,
        effective_from: anchor,
        amount: amount,
    })
    .await?;
    later_overrides().delete().await?;
    update!(item {
        ends_on: Some(previous_day(occurrence_date))
    })
    .await?;

    Ok(successor)
}

/// Whether the line has an occurrence before `date`: one a payment was matched to, or one still to
/// come this month or later (`hasOccurrencesBefore()`).
async fn has_occurrences_before(user: &User, item: &ForecastItem, date: Date) -> laravel::Result<bool> {
    let from = month_start(user.local_today(), 0);
    let paid = ForecastMatch::query()
        .filter(ForecastMatch::forecast_item_id.eq(item.id) & ForecastMatch::occurrence_date.lt(date))
        .exists()
        .await?;
    if paid {
        return Ok(true);
    }

    Ok(from < date
        && !occurrences::expand([&ExpandableItem::load(item.id).await?], from, previous_day(date)).is_empty())
}

/// The amount in force on the date: the latest version taking effect by then, else the first
/// (`amountOn()`).
///
/// # Errors
///
/// Fails when the versions can't be read.
pub async fn amount_on(item_id: Uuid, date: Date) -> laravel::Result<Option<i64>> {
    let versions = ForecastItemVersion::query()
        .filter(ForecastItemVersion::forecast_item_id.eq(item_id))
        .order_by(ForecastItemVersion::effective_from)
        .get()
        .await?;

    Ok(versions
        .iter()
        .rfind(|version| version.effective_from <= date)
        .or_else(|| versions.first())
        .map(|version| version.amount))
}

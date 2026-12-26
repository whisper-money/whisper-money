//! `App\Services\Forecast\OccurrenceExpander` and the data it reads and writes
//! (`Data\ExpandableItem`, `ItemVersion`, `ItemOverride`, `Occurrence`).
//!
//! Each occurrence takes its date from the schedule (the anchor plus a whole number of periods,
//! clamped to a short month) and its amount from the version in force on that date. An override
//! keyed on that scheduled date can change the amount, move it to another day or skip it; a moved
//! occurrence lands in the range by its new date. The shapes are the ones the page's client engine
//! (`resources/js/lib/forecast/expand-occurrences.ts`) takes.

use std::collections::HashMap;

use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde::{Deserialize, Serialize};

use crate::enums::ForecastFrequency;
use crate::models::ForecastItem;

/// The signed amount of a forecast line from a date on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemVersion {
    pub effective_from: Date,
    pub amount: i64,
}

/// A "this month only" change to the occurrence the schedule puts on `occurrence_date`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemOverride {
    pub occurrence_date: Date,
    #[serde(default)]
    pub amount: Option<i64>,
    #[serde(default)]
    pub moved_to: Option<Date>,
    #[serde(default)]
    pub skipped: bool,
}

/// What the expander needs from a forecast line, detached from the model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExpandableItem {
    pub id: String,
    pub account_id: String,
    #[serde(default)]
    pub destination_account_id: Option<String>,
    pub frequency: ForecastFrequency,
    pub anchor_date: Date,
    #[serde(default)]
    pub ends_on: Option<Date>,
    pub versions: Vec<ItemVersion>,
    #[serde(default)]
    pub overrides: Vec<ItemOverride>,
}

impl ExpandableItem {
    /// The stored line with its versions and overrides loaded, as the expander reads it.
    ///
    /// # Errors
    ///
    /// Fails when the line can't be read, or is gone (a `404`).
    pub async fn load(item_id: Uuid) -> laravel::Result<Self> {
        let item = ForecastItem::query()
            .filter(ForecastItem::id.eq(item_id))
            .with((ForecastItem::versions_by_date(), ForecastItem::overrides))
            .first()
            .await?
            .ok_or_else(|| laravel::abort(404))?;

        Ok(Self::from_model(&item))
    }

    /// The bare schedule: every occurrence on the date the schedule gives it.
    #[must_use]
    pub fn without_overrides(mut self) -> Self {
        self.overrides.clear();

        self
    }

    /// The line with its loaded versions and overrides, as `ExpandableItem::fromModel()` reads it.
    /// A transfer out of the app has no destination here, so it moves only the source account.
    #[must_use]
    pub fn from_model(item: &ForecastItem) -> Self {
        Self {
            id: item.id.to_string(),
            account_id: item.account_id.to_string(),
            destination_account_id: item.destination_account_id.map(|id| id.to_string()),
            frequency: item.frequency,
            anchor_date: item.anchor_date,
            ends_on: item.ends_on,
            versions: item
                .versions
                .iter()
                .map(|version| ItemVersion {
                    effective_from: version.effective_from,
                    amount: version.amount,
                })
                .collect(),
            overrides: item
                .overrides
                .iter()
                .map(|override_| ItemOverride {
                    occurrence_date: override_.occurrence_date,
                    amount: override_.amount,
                    moved_to: override_.moved_to,
                    skipped: override_.skipped,
                })
                .collect(),
        }
    }
}

/// One dated movement of a forecast line. `occurrence_date` is the date its schedule gives it,
/// which matching and overrides key on; `date` is when it is expected to land, after any move.
/// `amount` is signed from the line's account: a transfer takes it from `account_id` and gives its
/// opposite to `destination_account_id`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Occurrence {
    pub item_id: String,
    pub account_id: String,
    #[serde(default)]
    pub destination_account_id: Option<String>,
    pub date: Date,
    pub occurrence_date: Date,
    pub amount: i64,
}

impl Occurrence {
    #[must_use]
    pub const fn is_transfer(&self) -> bool {
        self.destination_account_id.is_some()
    }
}

/// Every occurrence of the lines that lands between `from` and `to`, sorted by date, then line
/// id, then scheduled date.
#[must_use]
pub fn expand<'a>(items: impl IntoIterator<Item = &'a ExpandableItem>, from: Date, to: Date) -> Vec<Occurrence> {
    let mut occurrences: Vec<Occurrence> = items.into_iter().flat_map(|item| expand_item(item, from, to)).collect();

    occurrences.sort_by(|a, b| {
        a.date
            .cmp(&b.date)
            .then_with(|| a.item_id.cmp(&b.item_id))
            .then_with(|| a.occurrence_date.cmp(&b.occurrence_date))
    });

    occurrences
}

fn expand_item(item: &ExpandableItem, from: Date, to: Date) -> Vec<Occurrence> {
    if item.versions.is_empty() {
        return Vec::new();
    }

    let mut versions = item.versions.clone();
    versions.sort_by_key(|version| version.effective_from);
    let overrides: HashMap<Date, &ItemOverride> = item
        .overrides
        .iter()
        .map(|override_| (override_.occurrence_date, override_))
        .collect();

    scheduled_dates(item, last_scheduled_date(item, to))
        .into_iter()
        .filter_map(|scheduled| occurrence_on(item, &versions, scheduled, overrides.get(&scheduled).copied()))
        .filter(|occurrence| occurrence.date >= from && occurrence.date <= to)
        .collect()
}

/// How far the schedule is walked: to the end of the range, or past it when an override moves a
/// later occurrence back into the range; never past the line's end.
fn last_scheduled_date(item: &ExpandableItem, to: Date) -> Date {
    let last = item
        .overrides
        .iter()
        .filter(|override_| override_.moved_to.is_some())
        .map(|override_| override_.occurrence_date)
        .fold(to, Date::max);

    item.ends_on.filter(|ends_on| *ends_on < last).unwrap_or(last)
}

fn scheduled_dates(item: &ExpandableItem, until: Date) -> Vec<Date> {
    if item.frequency == ForecastFrequency::Once {
        return if item.anchor_date <= until {
            vec![item.anchor_date]
        } else {
            Vec::new()
        };
    }

    (0..)
        .map_while(|period| {
            item.frequency
                .occurrence(item.anchor_date, period)
                .filter(|date| *date <= until)
        })
        .collect()
}

fn occurrence_on(
    item: &ExpandableItem,
    versions: &[ItemVersion],
    scheduled: Date,
    override_: Option<&ItemOverride>,
) -> Option<Occurrence> {
    if override_.is_some_and(|override_| override_.skipped) {
        return None;
    }

    Some(Occurrence {
        item_id: item.id.clone(),
        account_id: item.account_id.clone(),
        destination_account_id: item.destination_account_id.clone(),
        date: override_.and_then(|override_| override_.moved_to).unwrap_or(scheduled),
        occurrence_date: scheduled,
        amount: override_
            .and_then(|override_| override_.amount)
            .unwrap_or_else(|| amount_on(versions, scheduled)),
    })
}

/// The amount of the latest version in force on the date; before the first version, the first.
fn amount_on(versions: &[ItemVersion], date: Date) -> i64 {
    versions
        .iter()
        .rfind(|version| version.effective_from <= date)
        .unwrap_or(&versions[0])
        .amount
}

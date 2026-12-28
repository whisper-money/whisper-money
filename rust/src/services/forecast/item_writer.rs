//! `App\Services\Forecast\ForecastItemWriter` and `Data\NewForecastLine`: the concrete lines of
//! the forecast being added, changed for one occurrence or from one on, and stopped. A change is
//! worked out in memory and then stored, so what the user simulates is what keeping it stores.

use laravel::db;
use laravel::model::{BelongsTo, HasMany, create, update};
use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde_json::{Map, Value};

use crate::enums::{ForecastConfidence, ForecastFrequency, ForecastItemKind, ForecastItemSource};
use crate::http::handlers::translate;
use crate::models::{ForecastItem, ForecastItemOverride, ForecastItemVersion, ForecastMatch, User};
use crate::rules::{RawInput, laravel_uuid};
use crate::services::forecast::calendar::{month_start, on_day, previous_day};
use crate::services::forecast::match_rules;
use crate::services::forecast::occurrences::{self, ExpandableItem, ItemOverride, ItemVersion};
use crate::services::forecast::plan::PlanItem;
use crate::services::forecast::suggestions::ForecastCandidate;
use crate::support::dates::now_seconds;
use crate::support::money::round_half_away;

/// The id of a line being simulated: it is never stored (`ForecastItem::SIMULATED_ID`).
pub const SIMULATED_ID: Uuid = Uuid::nil();

/// The days a payment may stray from a line's date by default, as the column has it.
const DEFAULT_WINDOW_DAYS: u16 = 3;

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

    /// The line the "add" sheet describes, from its validated fields: a positive `amount` whose sign
    /// follows `type`, and a transfer named "Transfer" unless the user named it (`fromInput()`).
    ///
    /// # Errors
    ///
    /// Fails with a 500 when the fields are not validated ones.
    pub fn from_input(input: &Map<String, Value>) -> laravel::Result<Self> {
        let kind = text(input, "type");
        let amount = required(input, "amount", number)?;
        let destination_account_id = text(input, "destination_account_id").and_then(laravel_uuid);
        // PHP's `trim($name) ?: __('Transfer')`: "0" is as empty as "".
        let name = match text(input, "name").map_or("", str::trim) {
            "" | "0" => translate("Transfer"),
            name => name.to_owned(),
        };

        Ok(Self {
            ends_on: day(input, "ends_on"),
            category_id: text(input, "category_id").and_then(laravel_uuid),
            destination_account_id,
            destination_external: kind == Some("transfer") && destination_account_id.is_none(),
            ..Self::new(
                required(input, "account_id", |input, key| {
                    text(input, key).and_then(laravel_uuid)
                })?,
                name,
                if kind == Some("income") { amount } else { -amount },
                required(input, "frequency", frequency)?,
                required(input, "date", day)?,
            )
        })
    }

    #[must_use]
    pub const fn is_transfer(&self) -> bool {
        self.destination_account_id.is_some() || self.destination_external
    }
}

fn text<'a>(input: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    input.get(key)?.as_str()
}

fn day(input: &Map<String, Value>, key: &str) -> Option<Date> {
    text(input, key)?.trim().parse().ok()
}

fn frequency(input: &Map<String, Value>, key: &str) -> Option<ForecastFrequency> {
    serde_json::from_value(input.get(key)?.clone()).ok()
}

/// A field that passed `integer`, whatever it was written as.
fn number(input: &Map<String, Value>, key: &str) -> Option<i64> {
    RawInput::default().integer(key, input.get(key))
}

fn required<T>(
    input: &Map<String, Value>,
    key: &str,
    read: impl Fn(&Map<String, Value>, &str) -> Option<T>,
) -> laravel::Result<T> {
    read(input, key).ok_or_else(|| laravel::abort(500))
}

/// `round(abs($amount) * $share)`: how far a payment may stray from a line's amount.
#[must_use]
pub fn tolerance_of(amount: i64, share: f64) -> i64 {
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        reason = "a minor-unit amount scaled in floats, as PHP does"
    )]
    let tolerance = round_half_away(amount.abs() as f64 * share) as i64;

    tolerance
}

/// The line as it would be stored, without storing it: what the forecast is worked out with while
/// the user simulates it (`draft()`).
#[must_use]
pub fn draft(user: &User, space_id: Uuid, line: NewForecastLine) -> PlanItem {
    let match_rules = line.match_rules.clone().or_else(|| {
        if line.is_transfer() {
            None
        } else {
            match_rules::for_name(&line.name)
        }
    });
    let item = ForecastItem {
        id: SIMULATED_ID,
        user_id: user.id,
        space_id: Some(space_id),
        account_id: line.account_id,
        destination_account_id: line.destination_account_id,
        destination_external: line.destination_account_id.is_none() && line.destination_external,
        category_id: line.category_id,
        name: line.name,
        kind: ForecastItemKind::for_frequency(line.frequency),
        frequency: line.frequency,
        anchor_date: line.anchor_date,
        ends_on: line.ends_on,
        source: line.source,
        confidence: ForecastConfidence::High,
        match_rules_json: match_rules,
        date_window_days: DEFAULT_WINDOW_DAYS,
        amount_tolerance: line
            .amount_tolerance
            .unwrap_or_else(|| tolerance_of(line.amount, DEFAULT_TOLERANCE)),
        fingerprint: line.fingerprint,
        archived_at: None,
        created_at: None,
        updated_at: None,
        deleted_at: None,
        user: BelongsTo::default(),
        account: BelongsTo::default(),
        destination_account: BelongsTo::default(),
        category: BelongsTo::default(),
        versions: HasMany::default(),
        overrides: HasMany::default(),
        matches: HasMany::default(),
        __connection: Default::default(),
    };
    // Not `from_model()`: a line that isn't stored has no relations to read.
    let expandable = ExpandableItem {
        id: item.id.to_string(),
        account_id: item.account_id.to_string(),
        destination_account_id: item.destination_account_id.map(|id| id.to_string()),
        frequency: item.frequency,
        anchor_date: item.anchor_date,
        ends_on: item.ends_on,
        versions: vec![ItemVersion {
            effective_from: line.anchor_date,
            amount: line.amount,
        }],
        overrides: Vec::new(),
    };

    PlanItem {
        item,
        expandable,
        simulated: true,
    }
}

/// Adds a line and its first amount (`create()`).
///
/// # Errors
///
/// Fails when the rows can't be written.
pub async fn create(user: &User, space_id: Uuid, line: NewForecastLine) -> laravel::Result<ForecastItem> {
    let line = draft(user, space_id, line);

    db::transaction(async |_| insert(&line).await).await
}

/// A change to a line the user already has (`Data\ForecastItemEdit`): to one occurrence ("only
/// this month") or to it and every one after it ("from this month on"). `amount` is signed like the
/// line, `None` when it stays; a new repetition only applies from here on; `day` moves the
/// occurrence, or the schedule, to another day of its month.
#[derive(Clone, Copy, Debug)]
pub struct ItemEdit {
    pub from_here: bool,
    pub occurrence_date: Date,
    pub amount: Option<i64>,
    pub frequency: Option<ForecastFrequency>,
    pub day: Option<i8>,
}

impl ItemEdit {
    /// The edit the line sheet describes, from its validated fields: a positive `amount` that keeps
    /// the sign the line has on the occurrence (`fromInput()`).
    ///
    /// # Errors
    ///
    /// Fails with a 500 when the fields are not validated ones.
    pub fn from_input(line: &ExpandableItem, input: &Map<String, Value>) -> laravel::Result<Self> {
        let occurrence_date = required(input, "occurrence_date", day)?;
        let is_income = amount_on(&line.versions, occurrence_date).unwrap_or(0) > 0;

        Ok(Self {
            from_here: text(input, "scope") == Some("from_here"),
            occurrence_date,
            amount: number(input, "amount").map(|amount| if is_income { amount } else { -amount }),
            frequency: frequency(input, "frequency"),
            day: number(input, "day").and_then(|day| i8::try_from(day).ok()),
        })
    }
}

/// Stores the change (`change()`): "only this month" stores an override of that occurrence; "from
/// this month on" changes the line, and may carry it on as a new one, which is returned.
///
/// # Errors
///
/// Fails when the rows can't be read or written.
pub async fn change(user: &User, item: ForecastItem, edit: &ItemEdit) -> laravel::Result<ForecastItem> {
    db::transaction(async |_| {
        let stored = PlanItem::load(item.clone()).await?;
        let mut line = stored.clone();
        let successor = apply_edit(user, &mut line, edit).await?;
        let item = store(stored, &line).await?;

        match successor {
            Some(successor) => insert(&successor).await,
            None => Ok(item),
        }
    })
    .await
}

/// The line as the change would leave it, without storing anything: what the forecast is worked out
/// with while the user simulates the change (`preview()`). The line keeps its id, so what was paid
/// of it still counts; a new line it carries on as takes [`SIMULATED_ID`].
///
/// # Errors
///
/// Fails when what was paid of the line can't be read.
pub async fn preview(user: &User, mut line: PlanItem, edit: &ItemEdit) -> laravel::Result<Vec<PlanItem>> {
    let successor = apply_edit(user, &mut line, edit).await?;

    Ok([Some(line), successor]
        .into_iter()
        .flatten()
        .map(|line| PlanItem {
            simulated: true,
            ..line
        })
        .collect())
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

/// Applies the change to the line in memory (`applyEdit()`). Returns the new line the change
/// carries it on as, when it does.
async fn apply_edit(user: &User, line: &mut PlanItem, edit: &ItemEdit) -> laravel::Result<Option<PlanItem>> {
    let anchor = edit
        .day
        .map_or(edit.occurrence_date, |day| on_day(edit.occurrence_date, day));
    if !edit.from_here {
        override_occurrence(line, edit.occurrence_date, edit.amount, edit.day.map(|_| anchor));
        return Ok(None);
    }

    let frequency = edit.frequency.unwrap_or(line.item.frequency);
    let mut successor = None;
    if frequency != line.item.frequency || anchor != edit.occurrence_date {
        successor = reschedule(user, line, edit.occurrence_date, anchor, frequency).await?;
    }
    if let Some(amount) = edit.amount {
        change_amount_from(
            &mut successor.as_mut().unwrap_or(line).expandable.versions,
            anchor,
            amount,
        );
    }

    Ok(successor)
}

/// "Only this month": another amount, or another day, for one occurrence (`overrideOccurrence()`).
/// A move to its own date puts it back.
fn override_occurrence(line: &mut PlanItem, occurrence_date: Date, amount: Option<i64>, moved_to: Option<Date>) {
    let overrides = &mut line.expandable.overrides;
    let index = overrides
        .iter()
        .position(|override_| override_.occurrence_date == occurrence_date)
        .unwrap_or_else(|| {
            overrides.push(ItemOverride {
                occurrence_date,
                ..ItemOverride::default()
            });
            overrides.len() - 1
        });
    let override_ = &mut overrides[index];

    override_.amount = amount.or(override_.amount);
    override_.moved_to = if moved_to == Some(occurrence_date) {
        None
    } else {
        moved_to.or(override_.moved_to)
    };
    override_.skipped = false;
}

/// The amount from `anchor` on: every later version goes, so the months after it take this one
/// (`changeAmountFrom()`).
fn change_amount_from(versions: &mut Vec<ItemVersion>, anchor: Date, amount: i64) {
    versions.retain(|version| version.effective_from <= anchor);
    if amount_on(versions, anchor) == Some(amount) {
        return;
    }

    match versions.iter_mut().find(|version| version.effective_from == anchor) {
        Some(version) => version.amount = amount,
        None => versions.push(ItemVersion {
            effective_from: anchor,
            amount,
        }),
    }
}

/// The new schedule from `occurrence_date` on: in place when the line has nothing before it, else
/// the line ends the day before and the one returned carries on (`reschedule()`).
async fn reschedule(
    user: &User,
    line: &mut PlanItem,
    occurrence_date: Date,
    anchor: Date,
    frequency: ForecastFrequency,
) -> laravel::Result<Option<PlanItem>> {
    let has_occurrences_before = has_occurrences_before(user, line, occurrence_date).await?;
    line.expandable
        .overrides
        .retain(|override_| override_.occurrence_date < occurrence_date);
    if !has_occurrences_before {
        set_schedule(line, anchor, frequency);
        return Ok(None);
    }

    let amount = amount_on(&line.expandable.versions, occurrence_date).ok_or_else(|| laravel::abort(500))?;
    let mut successor = line.clone();
    successor.item.id = SIMULATED_ID;
    successor.item.source = ForecastItemSource::Manual;
    successor.expandable.id = SIMULATED_ID.to_string();
    successor.expandable.versions = vec![ItemVersion {
        effective_from: anchor,
        amount,
    }];
    successor.expandable.overrides.clear();
    set_schedule(&mut successor, anchor, frequency);

    let ends_on = Some(previous_day(occurrence_date));
    line.item.ends_on = ends_on;
    line.expandable.ends_on = ends_on;

    Ok(Some(successor))
}

fn set_schedule(line: &mut PlanItem, anchor: Date, frequency: ForecastFrequency) {
    line.item.anchor_date = anchor;
    line.item.frequency = frequency;
    line.item.kind = ForecastItemKind::for_frequency(frequency);
    line.expandable.anchor_date = anchor;
    line.expandable.frequency = frequency;
}

/// Stores a line that has no row yet, with its amounts.
async fn insert(line: &PlanItem) -> laravel::Result<ForecastItem> {
    let item = &line.item;
    let created = create!(ForecastItem {
        user_id: item.user_id,
        space_id: item.space_id,
        account_id: item.account_id,
        destination_account_id: item.destination_account_id,
        destination_external: item.destination_external,
        category_id: item.category_id,
        name: item.name.clone(),
        kind: item.kind,
        frequency: item.frequency,
        anchor_date: item.anchor_date,
        ends_on: item.ends_on,
        source: item.source,
        confidence: item.confidence,
        match_rules_json: item.match_rules_json.clone(),
        date_window_days: item.date_window_days,
        amount_tolerance: item.amount_tolerance,
        fingerprint: item.fingerprint.clone(),
    })
    .await?;
    for version in &line.expandable.versions {
        create!(ForecastItemVersion {
            forecast_item_id: created.id,
            effective_from: version.effective_from,
            amount: version.amount,
        })
        .await?;
    }

    Ok(created)
}

/// Stores the line as changed in memory: its schedule, and the versions and overrides it holds,
/// deleting the ones it no longer does (`store()`).
async fn store(stored: PlanItem, line: &PlanItem) -> laravel::Result<ForecastItem> {
    let mut item = stored.item;
    let (before, after) = (&stored.expandable, &line.expandable);
    update!(item {
        anchor_date: line.item.anchor_date,
        frequency: line.item.frequency,
        kind: line.item.kind,
        ends_on: line.item.ends_on,
    })
    .await?;

    let kept: Vec<Date> = after.versions.iter().map(|version| version.effective_from).collect();
    let gone = gone(before.versions.iter().map(|version| version.effective_from), &kept);
    if !gone.is_empty() {
        ForecastItemVersion::query()
            .filter(ForecastItemVersion::forecast_item_id.eq(item.id) & ForecastItemVersion::effective_from.is_in(gone))
            .delete()
            .await?;
    }
    for version in after
        .versions
        .iter()
        .filter(|version| !before.versions.contains(version))
    {
        ForecastItemVersion::update_or_create(
            ForecastItemVersion::forecast_item_id.eq(item.id)
                & ForecastItemVersion::effective_from.eq(version.effective_from),
            create!(ForecastItemVersion {
                amount: version.amount,
                ..
            }),
        )
        .await?;
    }

    let kept: Vec<Date> = after
        .overrides
        .iter()
        .map(|override_| override_.occurrence_date)
        .collect();
    let gone = self::gone(
        before.overrides.iter().map(|override_| override_.occurrence_date),
        &kept,
    );
    if !gone.is_empty() {
        ForecastItemOverride::query()
            .filter(
                ForecastItemOverride::forecast_item_id.eq(item.id) & ForecastItemOverride::occurrence_date.is_in(gone),
            )
            .delete()
            .await?;
    }
    for override_ in after
        .overrides
        .iter()
        .filter(|override_| !before.overrides.contains(override_))
    {
        ForecastItemOverride::update_or_create(
            ForecastItemOverride::forecast_item_id.eq(item.id)
                & ForecastItemOverride::occurrence_date.eq(override_.occurrence_date),
            create!(ForecastItemOverride {
                amount: override_.amount,
                moved_to: override_.moved_to,
                skipped: override_.skipped,
                ..
            }),
        )
        .await?;
    }

    Ok(item)
}

/// The dates of the rows the line no longer holds.
fn gone(before: impl Iterator<Item = Date>, kept: &[Date]) -> Vec<Date> {
    before.filter(|date| !kept.contains(date)).collect()
}

/// Whether the line has an occurrence before `date`: one a payment was matched to, or one still to
/// come this month or later (`hasOccurrencesBefore()`).
async fn has_occurrences_before(user: &User, line: &PlanItem, date: Date) -> laravel::Result<bool> {
    let from = month_start(user.local_today(), 0);
    let paid = ForecastMatch::query()
        .filter(ForecastMatch::forecast_item_id.eq(line.item.id) & ForecastMatch::occurrence_date.lt(date))
        .exists()
        .await?;

    Ok(paid || (from < date && !occurrences::expand([&line.expandable], from, previous_day(date)).is_empty()))
}

/// The amount in force on the date: the latest version taking effect by then, else the first
/// (`amountOn()`). The versions come by date.
#[must_use]
pub fn amount_on(versions: &[ItemVersion], date: Date) -> Option<i64> {
    versions
        .iter()
        .rfind(|version| version.effective_from <= date)
        .or_else(|| versions.first())
        .map(|version| version.amount)
}

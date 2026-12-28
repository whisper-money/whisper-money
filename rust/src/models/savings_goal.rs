//! The `savings_goals` table: `App\Models\SavingsGoal`.

use std::collections::HashMap;

use laravel::db::{self, Condition, FromRow, col};
use laravel::model::{BelongsTo, Draft, Faker, HasMany, Hooks, IntoCreate, create, factory, model};
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use laravel::time::{Span, Timestamp, ToSpan, tz};
use serde::Serialize;

use crate::enums::{LabelSource, MonthlyTargetType, SavingsGoalKind};
use crate::models::concerns::{self, Archivable, BelongsToSpace, SoftDeletes};
use crate::models::{Account, Label, SavingsGoalPeriod, Space, Transaction, User, model_date, decimal_number};

/// A row of `savings_goals`: money set aside under a label, towards a total (`one_off`) or a
/// target every calendar month (`monthly`).
///
/// It serializes as the PHP model's `toArray()` does: without `space_id`, `user` and
/// `auto_tag_rule_id`.
///
/// The PHP model soft-deletes: a query must add [`SoftDeletes::not_deleted`] itself.
#[model(hooks)]
pub struct SavingsGoal {
    pub id: Uuid,
    pub user_id: Uuid,
    pub label_id: Option<Uuid>,
    #[serde(skip)]
    pub space_id: Option<Uuid>,
    pub name: String,
    #[default]
    pub kind: SavingsGoalKind,
    pub position: Option<u32>,
    pub target_amount: i64,
    #[default]
    pub initial_amount: i64,
    pub target_date: Option<Date>,
    pub monthly_target_type: Option<MonthlyTargetType>,
    pub monthly_target_amount: Option<i64>,
    #[serde(serialize_with = "decimal_number::serialize_option")]
    pub monthly_target_rate: Option<Decimal>,
    #[default]
    pub notify_on_month_end_reminder: bool,
    pub auto_tag_account_id: Option<Uuid>,
    #[serde(skip)]
    pub auto_tag_rule_id: Option<Uuid>,
    #[serde(serialize_with = "model_date::serialize")]
    pub archived_at: Option<Timestamp>,
    pub archived_saved_amount: Option<i64>,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub deleted_at: Option<Timestamp>,

    #[belongs_to]
    #[serde(skip)]
    pub user: BelongsTo<User>,
    #[belongs_to]
    pub space: BelongsTo<Option<Space>>,
    #[belongs_to(filter = Label::not_deleted())]
    pub label: BelongsTo<Option<Label>>,
    /// `label` deleted or not: archiving deletes it, and an archived goal keeps the name it saved
    /// under (`scopeListed`, the goal page).
    #[belongs_to(foreign_key = "label_id")]
    #[serde(skip)]
    pub label_with_trashed: BelongsTo<Option<Label>>,
    #[belongs_to(foreign_key = "auto_tag_account_id", filter = Account::not_deleted())]
    pub auto_tag_account: BelongsTo<Option<Account>>,
    /// The calendar months of a monthly goal, each with the target it was held to.
    #[has_many]
    pub periods: HasMany<SavingsGoalPeriod>,
}

impl Hooks for SavingsGoal {
    async fn creating(draft: &mut Draft<Self>) -> laravel::Result<()> {
        concerns::fill_default_space(draft).await
    }
}

impl BelongsToSpace for SavingsGoal {
    const USER_ID: laravel::model::Column<Self, Uuid> = Self::user_id;
    const SPACE_ID: laravel::model::Column<Self, Option<Uuid>> = Self::space_id;
}

impl SoftDeletes for SavingsGoal {
    const DELETED_AT: laravel::model::Column<Self, Option<Timestamp>> = Self::deleted_at;
}

impl Archivable for SavingsGoal {
    const ARCHIVED_AT: laravel::model::Column<Self, Option<Timestamp>> = Self::archived_at;
}

/// What tagged transactions add up to, each read by its account (`CONTRIBUTION_AMOUNT_SQL`):
/// on a savings account the money arriving is the contribution, elsewhere the money leaving.
const CONTRIBUTION_SUM_SQL: &str =
    "cast(sum(case when accounts.type = 'savings' then transactions.amount else -transactions.amount end) as signed)";

/// What the transactions tagged with one label contributed on one day (`contributionsByDay`).
#[derive(FromRow)]
pub struct DailyContribution {
    pub label_id: Uuid,
    pub day: Date,
    pub total: i64,
}

#[derive(FromRow)]
struct LabelContributions {
    label_id: Uuid,
    total: i64,
    earliest: Option<Date>,
}

/// How a goal with a target date stands against its ideal pace.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PaceStatus {
    Completed,
    Behind,
    Ahead,
    OnTrack,
    /// During the first month: nothing is late until it is over.
    Starting,
}

/// A goal's linear progress and projection (`SavingsGoal::project`), serialized with PHP's keys.
/// Amounts in minor units, `rate_per_day` in minor units per day, dates as `Y-m-d`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Projection {
    pub saved: i64,
    pub target: i64,
    pub percentage: f64,
    pub target_date: Option<Date>,
    pub rate_per_day: f64,
    pub expected_today: Option<i64>,
    pub status: Option<PaceStatus>,
    pub first_check: Option<Date>,
    pub estimated_date: Option<Date>,
    pub required_per_month: Option<i64>,
}

impl SavingsGoal {
    /// A monthly goal created in the last this-many days of a month gets that month as a partial
    /// one, with no verdict.
    pub const LATE_START_DAYS: i32 = 5;

    /// The largest target or starting amount, in minor units: 1,000,000,000.00, well inside the
    /// integers a browser holds exactly.
    pub const MAX_AMOUNT: i64 = 100_000_000_000;

    #[must_use]
    pub fn is_monthly(&self) -> bool {
        self.kind == SavingsGoalKind::Monthly
    }

    /// `scopeMonthly`.
    #[must_use]
    pub fn monthly() -> Condition {
        Self::kind.eq(SavingsGoalKind::Monthly)
    }

    /// A monthly goal still counting: not archived and not deleted, the ones the hourly command
    /// moves on (`monthly()->notArchived()`).
    #[must_use]
    pub fn running_monthly() -> Condition {
        Self::monthly() & Self::not_archived() & Self::not_deleted()
    }

    /// The goal's owner, or an error when they no longer exist: PHP reads their soft-deleted row as
    /// no owner at all, so `$goal->user->…` throws. Reads the loaded `user`.
    ///
    /// # Errors
    ///
    /// Fails when the owner is deleted.
    pub fn owner(&self) -> laravel::Result<&User> {
        if self.user.is_deleted() {
            return Err(laravel::Error::msg("the goal's owner no longer exists"));
        }

        Ok(&self.user)
    }

    /// `scopeOneOff`.
    #[must_use]
    pub fn one_off() -> Condition {
        Self::kind.eq(SavingsGoalKind::OneOff)
    }

    /// The running goal, of either kind, whose auto-tag rule already watches the account. Rules
    /// stop at the first match, so a second goal on the same account would never see a transfer.
    ///
    /// # Errors
    ///
    /// Fails when the goals can't be read.
    pub async fn auto_tagging_account(account_id: Uuid, except: Option<&Self>) -> laravel::Result<Option<Self>> {
        let mut running = Self::not_deleted() & Self::not_archived() & Self::auto_tag_account_id.eq(account_id);
        if let Some(except) = except {
            running &= Self::id.ne(except.id);
        }

        Self::query().filter(running).first().await
    }

    /// Transactions tagged with any of `label_ids`, joined to their owning account so a sum can
    /// read what each contributes (`CONTRIBUTION_AMOUNT_SQL`): on a savings account the money
    /// arriving is the contribution; on any other the tagged row is the outflow that funded the
    /// goal, so its sign flips. The join keeps deleted and archived accounts: money set aside
    /// stays set aside.
    fn tagged_contributions(label_ids: Vec<Uuid>) -> db::Builder {
        db::table("transactions")
            .join(
                "label_transaction",
                col("label_transaction.transaction_id").eq(col("transactions.id")),
            )
            .join("accounts", col("accounts.id").eq(col("transactions.account_id")))
            .filter(col("label_transaction.label_id").is_in(label_ids) & Transaction::not_deleted())
    }

    /// What the transactions tagged with `label_id` contributed over `from..=to`, by transaction
    /// date; `None` when none were tagged.
    ///
    /// # Errors
    ///
    /// Fails when the rows can't be read.
    pub async fn contributed_between(label_id: Uuid, from: Date, to: Date) -> laravel::Result<Option<i64>> {
        Self::tagged_contributions(vec![label_id])
            .filter(col("transactions.transaction_date").between(from, to))
            .value(db::raw!(CONTRIBUTION_SUM_SQL))
            .await
    }

    /// What each label's transactions contributed per day since `since`, one row per label and
    /// day: monthly goals fold these into months.
    ///
    /// # Errors
    ///
    /// Fails when the transactions can't be read.
    pub async fn contributions_by_day(label_ids: Vec<Uuid>, since: Date) -> laravel::Result<Vec<DailyContribution>> {
        Self::tagged_contributions(label_ids)
            .filter(col("transactions.transaction_date").ge(since))
            .select((
                db::raw!("label_transaction.label_id").alias("label_id"),
                db::raw!("transactions.transaction_date").alias("day"),
                db::raw!(CONTRIBUTION_SUM_SQL).alias("total"),
            ))
            .group_by(["label_transaction.label_id", "transactions.transaction_date"])
            .get::<DailyContribution>()
            .await
    }

    /// Money set aside toward the goal, in minor units: what was already saved when it was
    /// created plus what its tagged transactions contribute. An archived goal reads its snapshot:
    /// archiving deletes the label, so a sum would collapse.
    ///
    /// # Errors
    ///
    /// Fails when the label or the transactions can't be read.
    pub async fn saved_amount_in_cents(&self) -> laravel::Result<i64> {
        if self.is_archived() {
            return Ok(self.archived_saved_amount.unwrap_or(0));
        }
        let Some(label_id) = self.label_id else {
            return Ok(self.initial_amount);
        };
        if !Label::query()
            .filter(Label::id.eq(label_id) & Label::not_deleted())
            .exists()
            .await?
        {
            return Ok(self.initial_amount);
        }

        let totals = Self::contribution_totals(vec![label_id]).await?;

        Ok(self.initial_amount + totals.get(&label_id).map_or(0, |(total, _)| *total))
    }

    /// Each label's contributions and its earliest tagged day, in one grouped query.
    async fn contribution_totals(label_ids: Vec<Uuid>) -> laravel::Result<HashMap<Uuid, (i64, Option<Date>)>> {
        if label_ids.is_empty() {
            return Ok(HashMap::new());
        }

        Ok(Self::tagged_contributions(label_ids)
            .select((
                db::raw!("label_transaction.label_id").alias("label_id"),
                db::raw!(CONTRIBUTION_SUM_SQL).alias("total"),
                db::raw!("min(transactions.transaction_date)").alias("earliest"),
            ))
            .group_by(["label_transaction.label_id"])
            .get::<LabelContributions>()
            .await?
            .into_iter()
            .map(|row| (row.label_id, (row.total, row.earliest)))
            .collect())
    }

    /// The progress of one-off goals (`withStats`): each goal's array with its `stats`, the
    /// contributions of every goal read in one query. An archived goal keeps its snapshot.
    ///
    /// # Errors
    ///
    /// Fails when the transactions can't be read or a goal can't be serialized.
    pub async fn with_stats(goals: &[Self]) -> laravel::Result<Vec<serde_json::Value>> {
        let totals = Self::contribution_totals(goals.iter().filter_map(|goal| goal.label_id).collect()).await?;

        goals
            .iter()
            .map(|goal| {
                let (total, earliest) = goal
                    .label_id
                    .and_then(|id| totals.get(&id).copied())
                    .unwrap_or((0, None));
                let saved = if goal.is_archived() {
                    goal.archived_saved_amount.unwrap_or(0)
                } else {
                    goal.initial_amount + total
                };
                let mut row = serde_json::to_value(goal)?;
                row["stats"] = serde_json::to_value(goal.projection(saved, earliest))?;

                Ok(row)
            })
            .collect()
    }

    /// The goal's progress and projection, from what it saved and its earliest tagged day.
    #[must_use]
    pub fn projection(&self, saved: i64, earliest_contribution: Option<Date>) -> Projection {
        let created_at = self.created_at.unwrap_or_else(|| laravel::now().timestamp());

        Self::project(
            saved,
            self.target_amount,
            Self::effective_start(created_at, earliest_contribution),
            self.target_date,
            self.measured_at().to_zoned_datetime(tz::TimeZone::UTC).date(),
            self.initial_amount,
        )
    }

    /// The timezone of the owner's calendar. Reads the loaded `user`, and panics when it isn't
    /// loaded.
    fn owner_timezone(&self) -> tz::TimeZone {
        User::calendar_timezone_of(Some(&*self.user))
    }

    /// The owner's date at `instant`.
    fn owner_date_of(&self, instant: Timestamp) -> Date {
        instant.to_zoned_datetime(self.owner_timezone()).date()
    }

    fn created_on(&self) -> Date {
        self.owner_date_of(self.created_at.unwrap_or_else(|| laravel::now().timestamp()))
    }

    /// The date it is for the goal's owner: the day that decides which month is in progress, which
    /// ones are over, and whether a reminder is due. Reads the loaded `user`.
    #[must_use]
    pub fn owner_today(&self) -> Date {
        laravel::now()
            .timestamp()
            .to_zoned_datetime(self.owner_timezone())
            .date()
    }

    /// The first day of the month the goal was created in, on its owner's calendar: its first
    /// month. Reads the loaded `user`.
    #[must_use]
    pub fn created_month(&self) -> Date {
        self.created_on().first_of_month()
    }

    /// Whether the goal was created in the last [`Self::LATE_START_DAYS`] days of `month`, too late
    /// to be held to a whole month's target. Reads the loaded `user`.
    #[must_use]
    pub fn started_late_in(&self, month: Date) -> bool {
        let end_of_month = month.last_of_month();
        let late_start = end_of_month.saturating_sub((Self::LATE_START_DAYS - 1).days());
        let created_on = self.created_on();

        created_on >= late_start && created_on <= end_of_month
    }

    /// Whether the goal was archived during `month`, on its owner's calendar. Reads the loaded
    /// `user`.
    #[must_use]
    pub fn was_archived_in(&self, month: Date) -> bool {
        self.archived_at.is_some_and(|archived_at| {
            let archived_on = self.owner_date_of(archived_at);
            archived_on.year() == month.year() && archived_on.month() == month.month()
        })
    }

    /// Whether `month` gets no verdict: the goal started late in it, or was archived during it.
    /// Reads the loaded `user`.
    #[must_use]
    pub fn is_partial_month(&self, month: Date) -> bool {
        self.started_late_in(month) || self.was_archived_in(month)
    }

    /// The moment the goal's figures are read at: an archived goal is frozen on the day it was
    /// archived, so its pace and projection stop moving too.
    #[must_use]
    pub fn measured_at(&self) -> Timestamp {
        self.archived_at.unwrap_or_else(|| laravel::now().timestamp())
    }

    /// The goal's timeline start: the earlier of its creation day and its first tagged
    /// transaction, so tagging older savings doesn't compress the window and inflate the rate.
    #[must_use]
    pub fn effective_start(created_at: Timestamp, earliest_contribution: Option<Date>) -> Date {
        let start = created_at.to_zoned_datetime(tz::TimeZone::UTC).date();

        earliest_contribution.map_or(start, |earliest| earliest.min(start))
    }

    /// Linear progress and projection, from primitives so it stays a pure function. Only what was
    /// added since `start` sets the pace: the starting balance was there on day one.
    #[must_use]
    pub fn project(
        saved: i64,
        target: i64,
        start: Date,
        target_date: Option<Date>,
        today: Date,
        initial_amount: i64,
    ) -> Projection {
        let days_elapsed = days_between(start, today).max(1);
        let rate_per_day = (saved - initial_amount) as f64 / f64::from(days_elapsed);
        let remaining = target - saved;

        let percentage = if target > 0 {
            round_to(saved as f64 / target as f64 * 100.0, 1)
        } else {
            0.0
        };

        let estimated_date = if saved >= target {
            Some(today)
        } else if rate_per_day > 0.0 {
            // A pace too slow to reach the target within jiff's calendar (about 20,000 years) has no
            // date to show; PHP would print one past the year 9999.
            let days = (remaining as f64 / rate_per_day).ceil() as i64;
            Span::new()
                .try_days(days)
                .ok()
                .and_then(|span| today.checked_add(span).ok())
        } else {
            None
        };

        let mut projection = Projection {
            saved,
            target,
            percentage,
            target_date,
            rate_per_day: round_to(rate_per_day, 2),
            expected_today: None,
            status: None,
            first_check: None,
            estimated_date,
            required_per_month: None,
        };

        let Some(target_date) = target_date else {
            return projection;
        };

        let first_check = first_check(start);
        let total_days = days_between(start, target_date).max(1);
        let expected_today = (initial_amount as f64
            + (target - initial_amount) as f64 * f64::from(days_elapsed.min(total_days)) / f64::from(total_days))
        .round() as i64;

        let mut status = pace_status(saved, target, expected_today);
        if today <= first_check && target_date > first_check {
            status = first_month_status(status, saved == initial_amount);
        }

        let days_left = days_between(today, target_date);
        projection.required_per_month = if remaining > 0 && days_left > 0 {
            Some((remaining as f64 / f64::from(days_left) * 30.0).round() as i64)
        } else if remaining <= 0 {
            Some(0)
        } else {
            None
        };
        projection.expected_today = Some(expected_today);
        projection.status = Some(status);
        projection.first_check = Some(first_check);

        projection
    }
}

/// Signed whole days from `from` to `to`, as Carbon's `diffInDays` between two midnights.
fn days_between(from: Date, to: Date) -> i32 {
    (to - from).get_days()
}

/// PHP's `round($value, $places)` since 8.4: half away from zero on the shortest decimal that reads
/// back as the float, so `0.575` rounds to `0.58` although its binary value is a hair below.
fn round_to(value: f64, places: usize) -> f64 {
    let shortest = value.abs().to_string();
    let (whole, fraction) = shortest.split_once('.').unwrap_or((&shortest, ""));
    if fraction.len() <= places {
        return value;
    }

    let kept = format!("{whole}{}", &fraction[..places]);
    let mut digits: u128 = kept.parse().unwrap_or_default();
    if fraction.as_bytes()[places] >= b'5' {
        digits += 1;
    }
    let rounded = digits as f64 / 10_f64.powi(places as i32);

    rounded.copysign(value)
}

/// Where the goal stands against its ideal pace, within a 2% tolerance band so a few cents either
/// way don't read as ahead or behind.
fn pace_status(saved: i64, target: i64, expected_today: i64) -> PaceStatus {
    let tolerance = target as f64 * 0.02;
    let saved = saved as f64;
    let expected_today = expected_today as f64;

    if saved >= target as f64 {
        PaceStatus::Completed
    } else if saved < expected_today - tolerance {
        PaceStatus::Behind
    } else if saved > expected_today + tolerance {
        PaceStatus::Ahead
    } else {
        PaceStatus::OnTrack
    }
}

/// The day the goal gets its first verdict: the end of its first month, or of the next one for a
/// goal started in its month's last [`SavingsGoal::LATE_START_DAYS`] days.
fn first_check(start: Date) -> Date {
    let end_of_month = start.last_of_month();

    if days_between(start, end_of_month) < SavingsGoal::LATE_START_DAYS {
        start.first_of_month().saturating_add(1.month()).last_of_month()
    } else {
        end_of_month
    }
}

/// During the first month, `behind`, and `on_track` with nothing added, read as `starting`.
fn first_month_status(status: PaceStatus, nothing_added: bool) -> PaceStatus {
    if status == PaceStatus::Behind || (status == PaceStatus::OnTrack && nothing_added) {
        PaceStatus::Starting
    } else {
        status
    }
}

// @parity policy:App\Policies\SavingsGoalPolicy
concerns::archivable_by_owner!(SavingsGoalPolicy for SavingsGoal);

/// `Database\Factories\SavingsGoalFactory`. Its label is a savings-goal label named like the goal;
/// pass the owner with `.recycle(&user)` so the label is theirs too, as PHP's factory makes it.
#[factory(SavingsGoal)]
pub struct SavingsGoalFactory;

impl SavingsGoalFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<SavingsGoal> {
        let name = format!("{} {}", fake.unique().word(), fake.unique().word());
        let today = laravel::now().date();
        let target_date = fake
            .boolean(50)
            .then(|| fake.date_between(today.saturating_add(1.month()), today.saturating_add(1.year())));
        let label_name = name.clone();

        create!(SavingsGoal {
            user: User::factory(),
            label: Label::factory().state(move |label, _| label.name(&label_name).source(LabelSource::SavingsGoal)),
            name,
            target_amount: fake.number(100_000..=5_000_000_i64),
            initial_amount: 0,
            target_date,
        })
    }

    /// A goal that starts over every calendar month with a fixed target.
    #[must_use]
    pub fn monthly(self, target_amount: i64) -> Self {
        self.state(move |goal, _| {
            goal.kind(SavingsGoalKind::Monthly)
                .target_amount(0)
                .target_date(None::<Date>)
                .monthly_target_type(Some(MonthlyTargetType::Amount))
                .monthly_target_amount(Some(target_amount))
                .monthly_target_rate(None::<Decimal>)
        })
    }

    /// A monthly goal whose target is a share of the user's usual income, in percent.
    #[must_use]
    pub fn income_rate(self, rate: Decimal) -> Self {
        self.monthly(30_000).state(move |goal, _| {
            goal.monthly_target_type(Some(MonthlyTargetType::IncomeRate))
                .monthly_target_amount(None::<i64>)
                .monthly_target_rate(Some(rate.clone()))
        })
    }

    /// A frozen goal: its label is gone and its progress is the snapshot, as archiving leaves it.
    #[must_use]
    pub fn archived(self, saved_amount: i64) -> Self {
        self.state(move |goal, _| {
            goal.archived_at(laravel::now().timestamp())
                .archived_saved_amount(Some(saved_amount))
        })
        .after_creating(|goal| async move {
            if let Some(label_id) = goal.label_id {
                Label::query()
                    .filter(Label::id.eq(label_id))
                    .update()
                    .deleted_at(laravel::now().timestamp())
                    .await?;
            }

            Ok(())
        })
    }
}

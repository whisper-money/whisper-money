//! `App\Services\Forecast\EstimateCalculator` with `ForecastBudgetTargets`, `Data\EstimateRow` and
//! `Data\CategoryEstimate`: what each parent category is expected to move on each account, income
//! and spend apart, month by month over the horizon.
//!
//! Each figure is the median of the three complete months before the start, over every
//! transaction but transfers between the user's accounts, one-offs and what paid a line the
//! forecast still projects; only the months since the account's first transaction count. A spend
//! parent with a budget that fits it takes the budget instead, less the concrete lines of that
//! parent in the month; the budget covers the accounts in the user's currency, each taking the
//! share of it it spent. A parent under 30 a month in the account's currency joins "Other income"
//! or "Other spending" (no category). An adjustment the user made replaces the figure for the
//! months it covers, the latest one winning. In the start month the estimate is what is left after
//! what already moved there.

use std::collections::{HashMap, HashSet};

use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde::Serialize;

use crate::enums::{BudgetPeriodType, ForecastEstimateBasis, ForecastEstimateKind};
use crate::models::concerns::{Archivable, BelongsToSpace, SoftDeletes};
use crate::models::{Account, Budget, ForecastEstimateAdjustment, Transaction, User};
use crate::services::forecast::calendar::{month_key, month_start};
use crate::services::forecast::median_of;
use crate::services::forecast::occurrences::Occurrence;
use crate::services::forecast::projector::MonthlyEstimate;
use crate::services::forecast::timing::{self, ByMonthAndDay};
use crate::services::forecast::transfers::pair;
use crate::services::forecast::{MEDIAN_MONTHS, history, past_months_since};
use crate::support::money;

const SMALL_ROW_MAJOR_UNITS: f64 = 30.0;

/// What one parent category is expected to move on one account in a `Y-m` month beyond the
/// concrete lines, in positive minor units (`Data\CategoryEstimate`). `category_id` is `None` for
/// "Other income" or "Other spending". `planned` is the month's whole figure, `spent` what the
/// start month already moved, `budget_amount` this account's share of the budget it stands on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryEstimate {
    pub account_id: Uuid,
    pub category_id: Option<Uuid>,
    pub month: String,
    pub amount: i64,
    pub basis: ForecastEstimateBasis,
    pub planned: Option<i64>,
    pub spent: i64,
    pub budget_amount: Option<i64>,
    pub kind: ForecastEstimateKind,
    pub day: Option<i64>,
    pub profile: Option<Vec<i64>>,
}

impl CategoryEstimate {
    #[must_use]
    pub fn is_income(&self) -> bool {
        self.kind == ForecastEstimateKind::Income
    }

    /// The amount as it moves the balance: positive for income, negative for spend.
    #[must_use]
    pub fn signed_amount(&self) -> i64 {
        if self.is_income() { self.amount } else { -self.amount }
    }

    #[must_use]
    pub fn to_monthly_estimate(&self) -> MonthlyEstimate {
        MonthlyEstimate {
            account_id: self.account_id.to_string(),
            month: self.month.clone(),
            amount: self.amount,
            kind: self.kind,
            category_id: self.category_id.map(|id| id.to_string()),
            day: self.day,
            profile: self.profile.clone(),
        }
    }
}

/// A row's side and parent category, `None` for "Other".
type Bucket = (ForecastEstimateKind, Option<Uuid>);

/// One row of an account's estimates before it is spread over the months (`Data\EstimateRow`).
#[derive(Clone, Debug)]
struct EstimateRow {
    median: i64,
    spent_now: i64,
    budget: Option<BudgetShare>,
    by_month_and_day: ByMonthAndDay,
}

#[derive(Clone, Copy, Debug)]
struct BudgetShare {
    limit: i64,
    share: f64,
}

impl EstimateRow {
    /// The row with a small one folded into it; only median rows fold, so this keeps its budget.
    fn folded_with(mut self, row: Self) -> Self {
        for (month, days) in row.by_month_and_day {
            let into = self.by_month_and_day.entry(month).or_default();
            for (day, amount) in days {
                timing::add(into, day, amount);
            }
        }
        self.median += row.median;
        self.spent_now += row.spent_now;

        self
    }

    const fn basis(&self) -> ForecastEstimateBasis {
        if self.budget.is_some() {
            ForecastEstimateBasis::Budget
        } else {
            ForecastEstimateBasis::Median
        }
    }

    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        reason = "PHP floors a float"
    )]
    fn budget_amount(&self) -> Option<i64> {
        self.budget
            .map(|budget| (budget.limit as f64 * budget.share).floor() as i64)
    }

    /// The month's figure before any adjustment: the median, or this account's share of the budget
    /// less the concrete lines of the month, never below zero.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        reason = "PHP floors a float"
    )]
    fn amount_for(&self, concrete_spend: i64) -> i64 {
        self.budget.map_or(self.median, |budget| {
            ((budget.limit - concrete_spend).max(0) as f64 * budget.share).floor() as i64
        })
    }
}

/// Every account's estimates over the horizon (`EstimateCalculator::estimate()`).
///
/// `accounts` are every account of the space the forecast includes, `occurrences` the concrete
/// lines' occurrences over the horizon and `item_categories` each line's category by line id.
///
/// # Errors
///
/// Fails when the history, the budgets or the adjustments can't be read.
pub async fn estimate(
    user: &User,
    space_id: Uuid,
    accounts: &[Account],
    start: Date,
    horizon_months: i32,
    occurrences: &[Occurrence],
    item_categories: &HashMap<String, Option<Uuid>>,
) -> laravel::Result<Vec<CategoryEstimate>> {
    let parents = history::parent_categories(user.id).await?;
    let months: Vec<String> = (0..horizon_months)
        .map(|offset| month_key(month_start(start, offset)))
        .collect();
    let account_ids: Vec<Uuid> = accounts.iter().map(|account| account.id).collect();
    let first_dates = history::first_transaction_dates(user.id, &account_ids).await?;
    let past_months: HashMap<Uuid, Vec<String>> = accounts
        .iter()
        .map(|account| {
            (
                account.id,
                past_months_since(start, first_dates.get(&account.id).copied().unwrap_or(start)),
            )
        })
        .collect();
    let flows = flows_by_bucket(user.id, space_id, accounts, start, &parents).await?;
    let eligible: Vec<&Account> = accounts
        .iter()
        .filter(|account| account.currency_code.eq_ignore_ascii_case(&user.currency_code))
        .collect();
    let budget_shares = budget_shares(user.id, space_id, &eligible, &flows, &parents, &past_months).await?;
    let eligible_ids: HashSet<String> = eligible.iter().map(|account| account.id.to_string()).collect();
    let concrete = concrete_spend_by_parent(occurrences, item_categories, &parents, &eligible_ids);
    let adjustments = adjustments(user.id, space_id, &account_ids, &parents).await?;
    let no_adjustments = Vec::new();
    let no_flows = AccountFlows::new();
    let mut estimates = Vec::new();

    for account in accounts {
        let account_adjustments = adjustments.get(&account.id).unwrap_or(&no_adjustments);
        let account_past = &past_months[&account.id];
        let rows = rows(
            account,
            flows.get(&account.id).unwrap_or(&no_flows),
            &budget_shares,
            account_adjustments,
            account_past,
            &months[0],
        );

        for ((kind, parent), row) in rows {
            let (day, profile) = if kind == ForecastEstimateKind::Income {
                (timing::income_day(&row.by_month_and_day, account_past), None)
            } else {
                (None, timing::expense_profile(&row.by_month_and_day, account_past))
            };
            let by_month = parent
                .filter(|_| kind == ForecastEstimateKind::Expense)
                .and_then(|parent| concrete.get(&parent));
            let bucket_adjustments = account_adjustments
                .iter()
                .find(|(bucket, _)| *bucket == (kind, parent))
                .map_or(&[][..], |(_, list)| list.as_slice());

            for (index, month) in months.iter().enumerate() {
                let adjustment = adjustment_covering(bucket_adjustments, month);
                let planned = adjustment.map_or_else(
                    || row.amount_for(by_month.and_then(|by_month| by_month.get(month)).copied().unwrap_or(0)),
                    |adjustment| adjustment.amount.max(0),
                );
                let spent = if index == 0 { row.spent_now } else { 0 };
                let amount = (planned - spent).max(0);

                if amount > 0 || spent > 0 || adjustment.is_some() {
                    estimates.push(CategoryEstimate {
                        account_id: account.id,
                        category_id: parent,
                        month: month.clone(),
                        amount,
                        basis: if adjustment.is_some() {
                            ForecastEstimateBasis::Adjustment
                        } else {
                            row.basis()
                        },
                        planned: Some(planned),
                        spent,
                        budget_amount: if adjustment.is_some() {
                            None
                        } else {
                            row.budget_amount()
                        },
                        kind,
                        day,
                        profile: profile.clone(),
                    });
                }
            }
        }
    }

    Ok(estimates)
}

/// A budget that fits one parent category: its monthly limit and each eligible account's share.
struct ParentBudget {
    parent: Uuid,
    limit: i64,
    shares: HashMap<Uuid, f64>,
}

/// An account's money by row, in the order the rows were first seen.
type AccountFlows = Vec<(Bucket, ByMonthAndDay)>;

/// Which side a transaction counts on, or `None` for a transfer, saving or investment
/// (`EstimateCalculator::sideOf()`).
#[must_use]
pub fn side_of(transaction: &Transaction) -> Option<ForecastEstimateKind> {
    if transaction.is_expense_side() {
        Some(ForecastEstimateKind::Expense)
    } else {
        transaction.is_income_side().then_some(ForecastEstimateKind::Income)
    }
}

/// Each included account's money by row, month and day, in its owner's share: spend net of refunds
/// on the spend side, money in on the income side. Transfers are paired over every account of the
/// space, so one to or from an account the forecast leaves out is internal too.
async fn flows_by_bucket(
    user_id: Uuid,
    space_id: Uuid,
    accounts: &[Account],
    start: Date,
    parents: &HashMap<Uuid, Uuid>,
) -> laravel::Result<HashMap<Uuid, AccountFlows>> {
    let transactions =
        history::estimable_transactions(user_id, space_id, month_start(start, -MEDIAN_MONTHS), start).await?;
    let legs = pair(&transactions);
    let included: HashMap<Uuid, &Account> = accounts.iter().map(|account| (account.id, account)).collect();
    let mut flows: HashMap<Uuid, AccountFlows> = HashMap::new();

    for transaction in &transactions {
        let Some(kind) = side_of(transaction) else { continue };
        let Some(account) = included.get(&transaction.account_id) else {
            continue;
        };
        if legs.get(&transaction.id).is_some_and(|leg| leg.is_internal()) {
            continue;
        }

        let parent = transaction.category_id.and_then(|id| parents.get(&id).copied());
        let share = account.share_of_amount(transaction.amount);
        let account_flows = flows.entry(transaction.account_id).or_default();
        let position = account_flows
            .iter()
            .position(|(bucket, _)| *bucket == (kind, parent))
            .unwrap_or_else(|| {
                account_flows.push(((kind, parent), ByMonthAndDay::new()));
                account_flows.len() - 1
            });
        let date = transaction.transaction_date;
        let signed = if kind == ForecastEstimateKind::Income {
            share
        } else {
            -share
        };
        timing::add(
            account_flows[position].1.entry(month_key(date)).or_default(),
            date.day(),
            signed,
        );
    }

    Ok(flows)
}

/// A row's total by month.
fn month_totals(by_month_and_day: &ByMonthAndDay) -> HashMap<&str, i64> {
    by_month_and_day
        .iter()
        .map(|(month, days)| (month.as_str(), timing::total(days)))
        .collect()
}

fn past_total(by_month: &HashMap<&str, i64>, past_months: &[String]) -> i64 {
    past_months
        .iter()
        .map(|month| by_month.get(month.as_str()).copied().unwrap_or(0))
        .sum()
}

/// Each fitting budget's limit and split over the accounts in the user's currency, by the spend
/// each had in its parent over its median months (or, with none, in anything; or all on the first
/// of them), in the order the budgets are read.
async fn budget_shares(
    user_id: Uuid,
    space_id: Uuid,
    eligible: &[&Account],
    flows: &HashMap<Uuid, AccountFlows>,
    parents: &HashMap<Uuid, Uuid>,
    past_months: &HashMap<Uuid, Vec<String>>,
) -> laravel::Result<Vec<ParentBudget>> {
    let Some(first) = eligible.first() else {
        return Ok(Vec::new());
    };

    let spend_of = |account_id: Uuid, parent: Option<Option<Uuid>>| -> i64 {
        flows.get(&account_id).map_or(0, |buckets| {
            buckets
                .iter()
                .filter(|((kind, bucket_parent), _)| {
                    *kind == ForecastEstimateKind::Expense && parent.is_none_or(|parent| parent == *bucket_parent)
                })
                .map(|(_, by_month_and_day)| past_total(&month_totals(by_month_and_day), &past_months[&account_id]))
                .sum()
        })
    };

    Ok(monthly_budgets_by_parent(user_id, space_id, parents)
        .await?
        .into_iter()
        .map(|(parent, limit)| {
            let shares = weights(eligible, |account_id| spend_of(account_id, Some(Some(parent))))
                .or_else(|| weights(eligible, |account_id| spend_of(account_id, None)))
                .unwrap_or_else(|| HashMap::from([(first.id, 1.0)]));
            ParentBudget { parent, limit, shares }
        })
        .collect())
}

/// Each account's part of the accounts' total weight, or `None` when every account weighs nothing.
#[allow(clippy::cast_precision_loss, reason = "PHP divides in floats")]
fn weights(accounts: &[&Account], weigh: impl Fn(Uuid) -> i64) -> Option<HashMap<Uuid, f64>> {
    let weights: Vec<(Uuid, i64)> = accounts
        .iter()
        .map(|account| (account.id, weigh(account.id).max(0)))
        .filter(|(_, weight)| *weight > 0)
        .collect();
    let total: i64 = weights.iter().map(|(_, weight)| weight).sum();

    (total > 0).then(|| {
        weights
            .into_iter()
            .map(|(id, weight)| (id, weight as f64 / total as f64))
            .collect()
    })
}

/// The monthly limit of each parent category a budget fits (`ForecastBudgetTargets::monthlyByParent()`):
/// a live monthly budget that is not a catch-all, tracks no label and only categories under one
/// parent. Several fitting the same parent add up; amounts are the latest period's limit.
async fn monthly_budgets_by_parent(
    user_id: Uuid,
    space_id: Uuid,
    parents: &HashMap<Uuid, Uuid>,
) -> laravel::Result<Vec<(Uuid, i64)>> {
    let budgets = Budget::query()
        .filter(
            Budget::user_id.eq(user_id)
                & Budget::for_space(space_id)
                & Budget::not_deleted()
                & Budget::not_archived()
                & Budget::is_catch_all.eq(false)
                & Budget::period_type.eq(BudgetPeriodType::Monthly),
        )
        .doesnt_have(Budget::labels)
        .with(Budget::categories)
        .with(Budget::periods.query(|periods| periods.order_by(crate::models::BudgetPeriod::start_date.desc())))
        .get()
        .await?;
    let mut targets: Vec<(Uuid, i64)> = Vec::new();

    for budget in &budgets {
        let limit = budget.periods.iter().next().map(|period| period.allocated_amount);

        if let (Some(parent), Some(limit)) = (sole_parent(budget, parents), limit) {
            match targets.iter_mut().find(|(seen, _)| *seen == parent) {
                Some((_, total)) => *total += limit,
                None => targets.push((parent, limit)),
            }
        }
    }

    Ok(targets)
}

/// The names of the live budgets that are not catch-alls the forecast can't stand on: not
/// monthly, tracking a label, or over categories under more than one parent
/// (`ForecastBudgetTargets::unusableNames()`).
///
/// # Errors
///
/// Fails when the budgets can't be read.
pub async fn unusable_budget_names(
    user_id: Uuid,
    space_id: Uuid,
    parents: &HashMap<Uuid, Uuid>,
) -> laravel::Result<Vec<String>> {
    let budgets = Budget::query()
        .filter(
            Budget::user_id.eq(user_id)
                & Budget::for_space(space_id)
                & Budget::not_deleted()
                & Budget::not_archived()
                & Budget::is_catch_all.eq(false),
        )
        .with(Budget::categories)
        .with(Budget::labels)
        .get()
        .await?;

    Ok(budgets
        .into_iter()
        .filter(|budget| {
            budget.period_type != BudgetPeriodType::Monthly
                || budget.labels.iter().next().is_some()
                || sole_parent(budget, parents).is_none()
        })
        .map(|budget| budget.name)
        .collect())
}

/// The one top-level category every category of the budget sits under, if there is one.
fn sole_parent(budget: &Budget, parents: &HashMap<Uuid, Uuid>) -> Option<Uuid> {
    let mut roots: Vec<Option<Uuid>> = Vec::new();
    for category in budget.categories.iter() {
        let root = parents.get(&category.id).copied();
        if !roots.contains(&root) {
            roots.push(root);
        }
    }

    match roots.as_slice() {
        [root] => *root,
        _ => None,
    }
}

/// The spend of the lines of each parent by month, over the accounts a budget can cover.
fn concrete_spend_by_parent(
    occurrences: &[Occurrence],
    item_categories: &HashMap<String, Option<Uuid>>,
    parents: &HashMap<Uuid, Uuid>,
    budget_account_ids: &HashSet<String>,
) -> HashMap<Uuid, HashMap<String, i64>> {
    let mut concrete: HashMap<Uuid, HashMap<String, i64>> = HashMap::new();

    for occurrence in occurrences {
        let parent = item_categories
            .get(&occurrence.item_id)
            .copied()
            .flatten()
            .and_then(|category| parents.get(&category).copied());
        let Some(parent) = parent else { continue };
        if occurrence.amount >= 0 || !budget_account_ids.contains(&occurrence.account_id) {
            continue;
        }

        *concrete
            .entry(parent)
            .or_default()
            .entry(month_key(occurrence.date))
            .or_insert(0) -= occurrence.amount;
    }

    concrete
}

/// The user's adjustments by account, then row in the order first seen, latest start first.
async fn adjustments(
    user_id: Uuid,
    space_id: Uuid,
    account_ids: &[Uuid],
    parents: &HashMap<Uuid, Uuid>,
) -> laravel::Result<HashMap<Uuid, Vec<(Bucket, Vec<ForecastEstimateAdjustment>)>>> {
    let adjustments = ForecastEstimateAdjustment::query()
        .filter(
            ForecastEstimateAdjustment::user_id.eq(user_id)
                & ForecastEstimateAdjustment::for_space(space_id)
                & ForecastEstimateAdjustment::account_id.is_in(account_ids.to_vec()),
        )
        .order_by(ForecastEstimateAdjustment::starts_on.desc())
        .get()
        .await?;
    let mut by_bucket: HashMap<Uuid, Vec<(Bucket, Vec<ForecastEstimateAdjustment>)>> = HashMap::new();

    for adjustment in adjustments {
        let bucket = (
            adjustment.kind,
            adjustment.category_id.and_then(|id| parents.get(&id).copied()),
        );
        let account = by_bucket.entry(adjustment.account_id).or_default();
        match account.iter_mut().find(|(seen, _)| *seen == bucket) {
            Some((_, list)) => list.push(adjustment),
            None => account.push((bucket, vec![adjustment])),
        }
    }

    Ok(by_bucket)
}

/// The rows of one account in order; small median rows fold into the "Other" row of their side
/// unless the user adjusted them.
fn rows(
    account: &Account,
    flows: &AccountFlows,
    budget_shares: &[ParentBudget],
    adjustments: &[(Bucket, Vec<ForecastEstimateAdjustment>)],
    past_months: &[String],
    start_month: &str,
) -> Vec<(Bucket, EstimateRow)> {
    let budgeted: Vec<(Bucket, BudgetShare)> = budget_shares
        .iter()
        .filter_map(|budget| {
            budget.shares.get(&account.id).map(|share| {
                (
                    (ForecastEstimateKind::Expense, Some(budget.parent)),
                    BudgetShare {
                        limit: budget.limit,
                        share: *share,
                    },
                )
            })
        })
        .collect();
    let mut buckets: Vec<Bucket> = Vec::new();
    for bucket in flows
        .iter()
        .map(|(bucket, _)| *bucket)
        .chain(adjustments.iter().map(|(bucket, _)| *bucket))
        .chain(budgeted.iter().map(|(bucket, _)| *bucket))
    {
        if !buckets.contains(&bucket) {
            buckets.push(bucket);
        }
    }
    let small_row = money::to_minor(SMALL_ROW_MAJOR_UNITS, &account.currency_code);
    let empty = ByMonthAndDay::new();
    let mut rows: Vec<(Bucket, EstimateRow)> = Vec::new();

    for bucket in buckets {
        let by_month_and_day = flows
            .iter()
            .find(|(seen, _)| *seen == bucket)
            .map_or(&empty, |(_, flows)| flows);
        let by_month = month_totals(by_month_and_day);
        let budget = budgeted
            .iter()
            .find(|(seen, _)| *seen == bucket)
            .map(|(_, budget)| *budget);
        let row = EstimateRow {
            median: median_of(
                past_months
                    .iter()
                    .map(|month| by_month.get(month.as_str()).copied().unwrap_or(0).max(0))
                    .collect(),
            ),
            spent_now: by_month.get(start_month).copied().unwrap_or(0).max(0),
            budget,
            by_month_and_day: by_month_and_day
                .iter()
                .filter(|(month, _)| past_months.contains(month))
                .map(|(month, days)| (month.clone(), days.clone()))
                .collect(),
        };
        let folds = budget.is_none() && row.median < small_row && !adjustments.iter().any(|(seen, _)| *seen == bucket);
        let target = if folds { (bucket.0, None) } else { bucket };

        match rows.iter().position(|(seen, _)| *seen == target) {
            Some(index) => {
                let existing = rows[index].1.clone();
                rows[index].1 = existing.folded_with(row);
            }
            None => rows.push((target, row)),
        }
    }

    rows
}

/// The latest-starting adjustment that covers part of the month.
fn adjustment_covering<'a>(
    adjustments: &'a [ForecastEstimateAdjustment],
    month: &str,
) -> Option<&'a ForecastEstimateAdjustment> {
    let first: Date = format!("{month}-01").parse().expect("a Y-m month");
    let last = first.last_of_month();

    adjustments
        .iter()
        .find(|adjustment| adjustment.starts_on <= last && adjustment.ends_on.is_none_or(|ends_on| ends_on >= first))
}

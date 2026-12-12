//! `App\Services\Forecast\ForecastPlanRows` and `TransferEstimateRows`: the forecast plan as the page
//! lists it. Income and spend are grouped under the user's parent categories, each group with its
//! concrete lines and its estimate, and the transfers are kept apart. Amounts are signed from the
//! account's side (a transfer into it is positive) and keyed by `Y-m` month, only for the months
//! shown. The month in progress also says what really happened: a line is `matched` once a
//! transaction paid it, `pending` while it is still to come.

use std::collections::{BTreeMap, HashMap, HashSet};

use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde::{Serialize, Serializer};

use crate::enums::{ForecastEstimateBasis, ForecastEstimateKind, ForecastFrequency};
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, Category, ForecastMatch, Transaction};
use crate::services::forecast::calendar::{horizon_end, month_key, month_start};
use crate::services::forecast::estimates::CategoryEstimate;
use crate::services::forecast::history;
use crate::services::forecast::occurrences::{ExpandableItem, Occurrence, expand};
use crate::services::forecast::plan::{ForecastPlan, PlanItem};
use crate::services::forecast::transfers::TransferEstimate;

/// The group key of the money no category covers.
const OTHER: &str = "other";

/// Payments of a line listed as "planned vs real" in its edit sheet.
const RECENT_PAYMENTS: usize = 3;

/// Amounts by `Y-m` month, sent as PHP sends an array: a list when empty.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MonthMap<V>(pub BTreeMap<String, V>);

impl<V: Serialize> Serialize for MonthMap<V> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.0.is_empty() {
            serializer.collect_seq(std::iter::empty::<V>())
        } else {
            serializer.collect_map(&self.0)
        }
    }
}

impl MonthMap<i64> {
    fn weight(&self) -> i64 {
        self.0.values().map(|amount| amount.abs()).sum()
    }
}

/// The month in progress of a line: what was planned and what really happened.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CurrentCell {
    pub planned: Option<i64>,
    pub real: Option<i64>,
    pub date: Option<Date>,
    pub status: &'static str,
}

/// A payment of a line on its own account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Payment {
    pub occurrence_date: Date,
    pub planned: i64,
    pub real: i64,
}

/// A line, or a usual transfer between two accounts, with what its edit sheet needs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LineRow {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub source: String,
    pub anchor_date: Date,
    pub direction: Option<&'static str>,
    pub counterparty_name: Option<String>,
    pub amounts: MonthMap<i64>,
    pub current: CurrentCell,
    pub account_id: Uuid,
    pub category_id: Option<Uuid>,
    /// The line as `resources/js/lib/forecast/expand-occurrences.ts` takes it.
    pub definition: ExpandableItem,
    pub occurrence_dates: MonthMap<Date>,
    pub match_text: Option<String>,
    pub amount_tolerance: i64,
    pub date_window_days: i64,
    pub payments: Vec<Payment>,
}

/// What the month in progress already spent or received of an estimate, and what is left.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct EstimateCurrent {
    pub spent: i64,
    pub planned: i64,
    pub left: i64,
}

/// The estimate of a group, signed by month, on one account when the view shows several.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EstimateLine {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_id: Option<Uuid>,
    pub kind: ForecastEstimateKind,
    pub basis: Option<ForecastEstimateBasis>,
    pub budget_amount: Option<i64>,
    pub amounts: MonthMap<i64>,
    pub current: Option<EstimateCurrent>,
}

/// The estimate of one account's group, or each account's in a view of several.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum GroupEstimates {
    One { estimate: Option<EstimateLine> },
    PerAccount { estimates: Vec<EstimateLine> },
}

/// What a group of several accounts really moved this month, in the user's currency.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct GroupCurrent {
    pub real: i64,
    pub pending: bool,
}

/// A parent category with its lines and its estimate.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupRow {
    pub key: String,
    pub section: &'static str,
    pub category_id: Option<String>,
    pub name: Option<String>,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub items: Vec<LineRow>,
    #[serde(flatten)]
    pub estimates: GroupEstimates,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub totals: Option<MonthMap<i64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current: Option<GroupCurrent>,
}

impl GroupRow {
    fn weight(&self) -> i64 {
        let estimates = match &self.estimates {
            GroupEstimates::One { estimate } => estimate.iter().map(|line| line.amounts.weight()).sum::<i64>(),
            GroupEstimates::PerAccount { estimates } => estimates.iter().map(|line| line.amounts.weight()).sum(),
        };

        estimates + self.items.iter().map(|line| line.amounts.weight()).sum::<i64>()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PlanRows {
    pub income: Vec<GroupRow>,
    pub expenses: Vec<GroupRow>,
    pub transfers: Vec<LineRow>,
}

/// The plan of one account (`build()`).
///
/// # Errors
///
/// Fails when the matches, the categories or the account names can't be read.
pub async fn build(
    user_id: Uuid,
    plan: &ForecastPlan,
    account: &Account,
    months: &[String],
) -> laravel::Result<PlanRows> {
    let items: Vec<&PlanItem> = plan
        .items
        .iter()
        .filter(|line| line.item.account_id == account.id || line.item.destination_account_id == Some(account.id))
        .collect();
    let estimates: Vec<&CategoryEstimate> = plan
        .category_estimates
        .iter()
        .filter(|estimate| estimate.account_id == account.id)
        .collect();
    let transfers = transfer_rows(&plan.transfer_estimates, Some(account.id), months, &projected_ids(plan));

    assemble(user_id, &items, &estimates, |_| account.id, months, false, transfers).await
}

/// The plan of every included account at once: each line is seen from its own account, a transfer
/// from its destination, and each group lists the estimate of every account that has one
/// (`buildAll()`).
///
/// # Errors
///
/// Fails when the matches, the categories or the account names can't be read.
pub async fn build_all(user_id: Uuid, plan: &ForecastPlan, months: &[String]) -> laravel::Result<PlanRows> {
    let items: Vec<&PlanItem> = plan.items.iter().collect();
    let estimates: Vec<&CategoryEstimate> = plan.category_estimates.iter().collect();
    let transfers = transfer_rows(&plan.transfer_estimates, None, months, &projected_ids(plan));

    assemble(
        user_id,
        &items,
        &estimates,
        |line| line.item.destination_account_id.unwrap_or(line.item.account_id),
        months,
        true,
        transfers,
    )
    .await
}

fn projected_ids(plan: &ForecastPlan) -> HashSet<Uuid> {
    plan.input
        .accounts
        .iter()
        .filter_map(|account| account.id.parse().ok())
        .collect()
}

fn first_day(month: &str) -> Date {
    format!("{month}-01").parse().expect("a month key")
}

#[allow(
    clippy::too_many_lines,
    reason = "one pass over the lines, then one over the estimates, as PHP's"
)]
async fn assemble(
    user_id: Uuid,
    items: &[&PlanItem],
    estimates: &[&CategoryEstimate],
    side_of: impl Fn(&PlanItem) -> Uuid,
    months: &[String],
    per_account_estimates: bool,
    estimated_transfers: Vec<LineRow>,
) -> laravel::Result<PlanRows> {
    let current_month = &months[0];
    let shown_count = i32::try_from(months.len()).expect("a few months");
    let sides: HashMap<String, Uuid> = items
        .iter()
        .map(|line| (line.item.id.to_string(), side_of(line)))
        .collect();
    let from = month_start(first_day(current_month), 0);
    let until = horizon_end(from, shown_count);
    let occurrences = expand(items.iter().map(|line| &line.expandable), from, until);
    let amounts = amounts_by_item(&occurrences, &sides);
    let dates = dates_in(&occurrences, current_month);
    let matched = matched_this_month(items, &sides, current_month).await?;
    let counterparts = counterpart_names(user_id, items, &sides).await?;
    let occurrence_dates = occurrence_dates(&occurrences);
    let payments = recent_payments(items).await?;
    let parents = history::parent_categories(user_id).await?;

    let mut income: Vec<(String, GroupParts)> = Vec::new();
    let mut expenses: Vec<(String, GroupParts)> = Vec::new();
    let mut transfers = Vec::new();

    for line in items {
        let item = &line.item;
        let id = item.id.to_string();
        let side = sides[&id];
        let row_amounts = amounts.get(&id).cloned().unwrap_or_default();
        let planned = row_amounts.0.get(current_month).copied();
        let real = matched.get(&id).copied();
        let is_transfer = item.destination_account_id.is_some();
        let incoming = item.destination_account_id == Some(side);
        let row = LineRow {
            id: id.clone(),
            name: item.name.clone(),
            kind: if is_transfer {
                "transfer".to_owned()
            } else {
                enum_value(&item.frequency)
            },
            source: enum_value(&item.source),
            anchor_date: item.anchor_date,
            direction: is_transfer.then_some(if incoming { "in" } else { "out" }),
            counterparty_name: if is_transfer {
                let other = if incoming {
                    Some(item.account_id)
                } else {
                    item.destination_account_id
                };
                other.and_then(|other| counterparts.get(&other).cloned())
            } else {
                None
            },
            amounts: row_amounts,
            current: current_cell(planned, real, dates.get(&id).copied()),
            account_id: item.account_id,
            category_id: item.category_id,
            definition: definition(&line.expandable, until),
            occurrence_dates: occurrence_dates.get(&id).cloned().unwrap_or_default(),
            match_text: needle(item.match_rules_json.as_ref()),
            amount_tolerance: item.amount_tolerance,
            date_window_days: i64::from(item.date_window_days),
            payments: payments.get(&item.id).cloned().unwrap_or_default(),
        };

        if is_transfer {
            transfers.push(row);
            continue;
        }

        let is_income = line
            .expandable
            .versions
            .last()
            .is_some_and(|version| version.amount > 0);
        let key = group_key(item.category_id, &parents);
        group(if is_income { &mut income } else { &mut expenses }, &key)
            .items
            .push(row);
    }

    for (is_income, by_group) in estimates_by_group(estimates) {
        let section = if is_income { &mut income } else { &mut expenses };
        for (key, by_account) in by_group {
            for (account_id, account_estimates) in by_account {
                let has_items = section
                    .iter()
                    .any(|(seen, parts)| *seen == key && !parts.items.is_empty());
                if is_set_to_nothing(&account_estimates, months) && !has_items {
                    continue;
                }

                let mut row = estimate_line(&account_estimates, months);
                let parts = group(section, &key);
                if per_account_estimates {
                    row.account_id = Some(account_id);
                    parts.estimates.push(row);
                } else {
                    parts.estimate = Some(row);
                }
            }
        }
    }

    let keys: Vec<Uuid> = income
        .iter()
        .chain(&expenses)
        .filter_map(|(key, _)| key.parse().ok())
        .collect();
    let categories = categories(keys).await?;
    let mut transfers: Vec<LineRow> = transfers.into_iter().chain(estimated_transfers).collect();
    transfers.sort_by_key(|row| -row.amounts.weight());

    Ok(PlanRows {
        income: group_rows("income", income, &categories, per_account_estimates),
        expenses: group_rows("expenses", expenses, &categories, per_account_estimates),
        transfers,
    })
}

/// A group's lines and estimates as they are gathered.
#[derive(Default)]
struct GroupParts {
    items: Vec<LineRow>,
    estimate: Option<EstimateLine>,
    estimates: Vec<EstimateLine>,
}

fn group<'a>(groups: &'a mut Vec<(String, GroupParts)>, key: &str) -> &'a mut GroupParts {
    let index = groups.iter().position(|(seen, _)| seen == key).unwrap_or_else(|| {
        groups.push((key.to_owned(), GroupParts::default()));
        groups.len() - 1
    });

    &mut groups[index].1
}

/// An enum's stored value, as PHP's `->value`.
fn enum_value<T: Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// The line up to `until`: versions and overrides after it are left out.
fn definition(line: &ExpandableItem, until: Date) -> ExpandableItem {
    ExpandableItem {
        versions: line
            .versions
            .iter()
            .filter(|version| version.effective_from <= until)
            .cloned()
            .collect(),
        overrides: line
            .overrides
            .iter()
            .filter(|override_| {
                override_.occurrence_date <= until && override_.moved_to.unwrap_or(override_.occurrence_date) <= until
            })
            .cloned()
            .collect(),
        ..line.clone()
    }
}

/// The text a line is recognised by, when its rule is a plain "description contains"
/// (`ForecastMatchRules::needle()`).
fn needle(rules: Option<&serde_json::Value>) -> Option<String> {
    let operands = rules?.get("in")?.as_array()?;
    if operands.len() != 2 || operands[1] != serde_json::json!({ "var": "description" }) {
        return None;
    }

    operands[0].as_str().map(str::to_owned)
}

/// An amount booked on `booked_on`, as the account `side` sees it: the other leg of a transfer has
/// the opposite sign.
fn signed_for(side: Uuid, booked_on: Uuid, amount: i64) -> i64 {
    if booked_on == side { amount } else { -amount }
}

fn amounts_by_item(occurrences: &[Occurrence], sides: &HashMap<String, Uuid>) -> HashMap<String, MonthMap<i64>> {
    let mut amounts: HashMap<String, MonthMap<i64>> = HashMap::new();

    for occurrence in occurrences {
        let booked_on = occurrence.account_id.parse().expect("an account id");
        let signed = signed_for(sides[&occurrence.item_id], booked_on, occurrence.amount);
        *amounts
            .entry(occurrence.item_id.clone())
            .or_default()
            .0
            .entry(month_key(occurrence.date))
            .or_default() += signed;
    }

    amounts
}

/// The day each line is due in `month`, the first one when it has several.
fn dates_in(occurrences: &[Occurrence], month: &str) -> HashMap<String, Date> {
    let mut dates = HashMap::new();
    for occurrence in occurrences
        .iter()
        .filter(|occurrence| month_key(occurrence.date) == month)
    {
        dates.entry(occurrence.item_id.clone()).or_insert(occurrence.date);
    }

    dates
}

/// The occurrence each month shown holds, by line.
fn occurrence_dates(occurrences: &[Occurrence]) -> HashMap<String, MonthMap<Date>> {
    let mut dates: HashMap<String, MonthMap<Date>> = HashMap::new();
    for occurrence in occurrences {
        dates
            .entry(occurrence.item_id.clone())
            .or_default()
            .0
            .entry(month_key(occurrence.date))
            .or_insert(occurrence.occurrence_date);
    }

    dates
}

/// What the live transactions that paid each line in `month` add up to, from the line's side.
async fn matched_this_month(
    items: &[&PlanItem],
    sides: &HashMap<String, Uuid>,
    month: &str,
) -> laravel::Result<HashMap<String, i64>> {
    let start = first_day(month);
    let matches = ForecastMatch::query()
        .filter(
            ForecastMatch::forecast_item_id.is_in(items.iter().map(|line| line.item.id).collect::<Vec<_>>())
                & ForecastMatch::occurrence_date.between(start, horizon_end(start, 1)),
        )
        .with(ForecastMatch::transaction)
        .get()
        .await?;
    let mut real = HashMap::new();

    for found in matches {
        let Some(transaction) = live(&found) else {
            continue;
        };
        let id = found.forecast_item_id.to_string();
        let signed = signed_for(sides[&id], transaction.account_id, transaction.amount);
        *real.entry(id).or_default() += signed;
    }

    Ok(real)
}

fn live(found: &ForecastMatch) -> Option<&Transaction> {
    found
        .transaction
        .try_loaded()
        .filter(|transaction| !transaction.is_deleted())
}

/// The latest payments of each line on its own account, newest first: what was planned and what
/// was paid.
async fn recent_payments(items: &[&PlanItem]) -> laravel::Result<HashMap<Uuid, Vec<Payment>>> {
    let accounts: HashMap<Uuid, Uuid> = items.iter().map(|line| (line.item.id, line.item.account_id)).collect();
    let matches = ForecastMatch::query()
        .filter(
            ForecastMatch::forecast_item_id.is_in(accounts.keys().copied().collect::<Vec<_>>())
                & ForecastMatch::transaction.exists_where(Transaction::not_deleted()),
        )
        .with(ForecastMatch::transaction)
        .order_by(ForecastMatch::occurrence_date.desc())
        .get()
        .await?;
    let mut by_item: HashMap<Uuid, Vec<Payment>> = HashMap::new();

    for found in &matches {
        let Some(transaction) = found.transaction.try_loaded() else {
            continue;
        };
        let payments = by_item.entry(found.forecast_item_id).or_default();
        if transaction.account_id != accounts[&found.forecast_item_id] || payments.len() >= RECENT_PAYMENTS {
            continue;
        }
        payments.push(Payment {
            occurrence_date: found.occurrence_date,
            planned: transaction.amount - found.deviation,
            real: transaction.amount,
        });
    }
    by_item.retain(|_, payments| !payments.is_empty());

    Ok(by_item)
}

/// The name of the other account of each transfer line, by account id; deleted accounts have none.
async fn counterpart_names(
    user_id: Uuid,
    items: &[&PlanItem],
    sides: &HashMap<String, Uuid>,
) -> laravel::Result<HashMap<Uuid, String>> {
    let ids: Vec<Uuid> = items
        .iter()
        .filter_map(|line| {
            let destination = line.item.destination_account_id?;
            Some(if line.item.account_id == sides[&line.item.id.to_string()] {
                destination
            } else {
                line.item.account_id
            })
        })
        .collect();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }

    Ok(Account::query()
        .filter(Account::user_id.eq(user_id) & Account::id.is_in(ids) & Account::not_deleted())
        .get()
        .await?
        .into_iter()
        .map(|account| (account.id, account.name))
        .collect())
}

fn current_cell(planned: Option<i64>, real: Option<i64>, date: Option<Date>) -> CurrentCell {
    let status = if real.is_some() {
        "matched"
    } else if planned.is_some() {
        "pending"
    } else {
        "none"
    };

    CurrentCell {
        planned,
        real,
        date,
        status,
    }
}

fn group_key(category_id: Option<Uuid>, parents: &HashMap<Uuid, Uuid>) -> String {
    category_id
        .and_then(|id| parents.get(&id))
        .map_or_else(|| OTHER.to_owned(), Uuid::to_string)
}

/// The estimates by side (income first seen or not), group, then account, in the order seen.
#[allow(clippy::type_complexity, reason = "PHP's nested arrays, kept in insertion order")]
fn estimates_by_group<'a>(
    estimates: &[&'a CategoryEstimate],
) -> Vec<(bool, Vec<(String, Vec<(Uuid, Vec<&'a CategoryEstimate>)>)>)> {
    let mut by_side: Vec<(bool, Vec<(String, Vec<(Uuid, Vec<&CategoryEstimate>)>)>)> = Vec::new();

    for estimate in estimates {
        let is_income = estimate.is_income();
        let key = estimate
            .category_id
            .map_or_else(|| OTHER.to_owned(), |id| id.to_string());
        let side = position_or_push(&mut by_side, &is_income);
        let by_key = position_or_push(side, &key);
        position_or_push(by_key, &estimate.account_id).push(estimate);
    }

    by_side
}

fn position_or_push<'a, K: PartialEq + Clone, V: Default>(entries: &'a mut Vec<(K, V)>, key: &K) -> &'a mut V {
    let index = entries.iter().position(|(seen, _)| seen == key).unwrap_or_else(|| {
        entries.push((key.clone(), V::default()));
        entries.len() - 1
    });

    &mut entries[index].1
}

/// Whether the user set the estimate to zero in every month shown and the month in progress moved
/// nothing on it.
fn is_set_to_nothing(estimates: &[&CategoryEstimate], months: &[String]) -> bool {
    !estimates
        .iter()
        .any(|estimate| months.contains(&estimate.month) && (estimate.amount > 0 || estimate.spent > 0))
}

/// The estimate of a group over the months shown (`estimateRow()`).
fn estimate_line(estimates: &[&CategoryEstimate], months: &[String]) -> EstimateLine {
    let mut amounts = MonthMap::default();
    let mut current = None;
    let mut basis: Option<(ForecastEstimateBasis, Option<i64>)> = None;

    for estimate in estimates.iter().filter(|estimate| months.contains(&estimate.month)) {
        if estimate.month == months[0] {
            current = Some(EstimateCurrent {
                spent: estimate.spent,
                planned: estimate.planned.unwrap_or(estimate.amount),
                left: estimate.amount,
            });
        } else {
            amounts.0.insert(estimate.month.clone(), estimate.signed_amount());
        }

        basis.get_or_insert((estimate.basis, estimate.budget_amount));
        if estimate.basis == ForecastEstimateBasis::Adjustment {
            basis = Some((estimate.basis, None));
        }
    }

    EstimateLine {
        account_id: None,
        kind: estimates
            .first()
            .map_or(ForecastEstimateKind::Expense, |estimate| estimate.kind),
        basis: basis.map(|(basis, _)| basis),
        budget_amount: basis.and_then(|(_, amount)| amount),
        amounts,
        current,
    }
}

/// The live categories among `ids`, by id.
async fn categories(ids: Vec<Uuid>) -> laravel::Result<HashMap<String, Category>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }

    Ok(Category::query()
        .filter(Category::id.is_in(ids) & Category::not_deleted())
        .get()
        .await?
        .into_iter()
        .map(|category| (category.id.to_string(), category))
        .collect())
}

/// The groups heaviest first, the uncategorized one last.
fn group_rows(
    section: &'static str,
    groups: Vec<(String, GroupParts)>,
    categories: &HashMap<String, Category>,
    per_account_estimates: bool,
) -> Vec<GroupRow> {
    let mut rows: Vec<GroupRow> = groups
        .into_iter()
        .map(|(key, mut parts)| {
            let category = categories.get(&key);
            parts.items.sort_by_key(|row| -row.amounts.weight());
            parts.estimates.sort_by_key(|row| -row.amounts.weight());
            GroupRow {
                category_id: (key != OTHER).then(|| key.clone()),
                name: category.map(|category| category.name.clone()),
                icon: category.and_then(|category| category.icon.clone()),
                color: category.and_then(|category| category.color.clone()),
                key,
                section,
                items: parts.items,
                estimates: if per_account_estimates {
                    GroupEstimates::PerAccount {
                        estimates: parts.estimates,
                    }
                } else {
                    GroupEstimates::One {
                        estimate: parts.estimate,
                    }
                },
                totals: None,
                current: None,
            }
        })
        .collect();
    rows.sort_by_key(|row| (row.key == OTHER, -row.weight()));

    rows
}

/// The usual transfers between the user's accounts as plan rows, one per pair, signed from
/// `account_id` or, for every account at once, from the destination when the forecast projects it
/// and from the source otherwise (`TransferEstimateRows::rows()`).
pub fn transfer_rows(
    estimates: &[TransferEstimate],
    account_id: Option<Uuid>,
    months: &[String],
    projected: &HashSet<Uuid>,
) -> Vec<LineRow> {
    let mut by_pair: Vec<(String, Vec<&TransferEstimate>)> = Vec::new();
    for estimate in estimates {
        if months.contains(&estimate.month) && account_id.is_none_or(|id| estimate.touches(id)) {
            position_or_push(&mut by_pair, &estimate.key()).push(estimate);
        }
    }

    by_pair
        .into_iter()
        .map(|(_, pair)| {
            let first = pair[0];
            let side = account_id.unwrap_or(if projected.contains(&first.to_account_id) {
                first.to_account_id
            } else {
                first.from_account_id
            });
            transfer_row(&pair, side, &months[0], account_id.is_none())
        })
        .collect()
}

fn transfer_row(estimates: &[&TransferEstimate], side: Uuid, current_month: &str, all_accounts: bool) -> LineRow {
    let first = estimates[0];
    let usual = estimates.get(1).copied().unwrap_or(first);
    let incoming = first.to_account_id == side;
    let sign = if incoming { 1 } else { -1 };
    let mut amounts = MonthMap::default();
    let mut current = current_cell(None, None, None);

    for estimate in estimates {
        let is_current = estimate.month == current_month;
        amounts.0.insert(
            estimate.month.clone(),
            sign * if is_current { estimate.planned } else { estimate.amount },
        );
        if is_current {
            current = CurrentCell {
                planned: Some(sign * estimate.planned),
                real: (estimate.moved > 0).then_some(sign * estimate.moved),
                date: Some(estimate.date),
                status: if estimate.amount > 0 { "pending" } else { "matched" },
            };
        }
    }

    LineRow {
        id: first.key(),
        name: first.to_account_name.clone(),
        kind: "transfer".to_owned(),
        source: "estimate".to_owned(),
        anchor_date: usual.date,
        direction: Some(if incoming { "in" } else { "out" }),
        counterparty_name: Some(if incoming || all_accounts {
            first.from_account_name.clone()
        } else {
            first.to_account_name.clone()
        }),
        amounts,
        current,
        account_id: first.from_account_id,
        category_id: None,
        definition: ExpandableItem {
            id: first.key(),
            account_id: first.from_account_id.to_string(),
            destination_account_id: Some(first.to_account_id.to_string()),
            frequency: ForecastFrequency::Monthly,
            anchor_date: usual.date,
            ends_on: None,
            versions: Vec::new(),
            overrides: Vec::new(),
        },
        occurrence_dates: MonthMap::default(),
        match_text: None,
        amount_tolerance: 0,
        date_window_days: 0,
        payments: Vec::new(),
    }
}

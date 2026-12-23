//! What a user's forecast in one space is projected from: `App\Services\Forecast\ForecastAccounts`
//! (the accounts it covers), `ForecastBalanceTrends` (the trend of an account with only balances)
//! and `ForecastPlanBuilder` with `Data\ForecastPlan`.

use std::collections::{BTreeMap, HashMap, HashSet};

use laravel::str::Uuid;
use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde::Serialize;

use crate::enums::AccountType;
use crate::models::concerns::{Archivable, BelongsToSpace, SoftDeletes};
use crate::models::{Account, ForecastAccountSetting, ForecastItem, Transaction, User};
use crate::services::balance_lookup::BalanceLookup;
use crate::services::forecast::accounts::{is_included_by_default, is_projection_only};
use crate::services::forecast::calendar::{horizon_end, month_start};
use crate::services::forecast::estimates::{self, CategoryEstimate};
use crate::services::forecast::occurrences::{ExpandableItem, Occurrence, expand};
use crate::services::forecast::projector::{ProjectionAccount, ProjectionInput};
use crate::services::forecast::transfers::{self, TransferEstimate};
use crate::services::forecast::trend::{self, BalanceTrend};

/// Days without a transaction that make an account balance-only.
const QUIET_DAYS: i64 = 90;

/// Complete months a balance trend is fitted over.
const TREND_MONTHS: i32 = 12;

/// The spaces the user holds live accounts in (`ForecastAccounts::spaceIds()`).
///
/// # Errors
///
/// Fails when the accounts can't be read.
pub async fn space_ids(user_id: Uuid) -> laravel::Result<Vec<Uuid>> {
    let ids: Vec<Option<Uuid>> = Account::query()
        .filter(Account::user_id.eq(user_id) & Account::space_id.is_not_null() & Account::not_deleted())
        .distinct()
        .pluck(Account::space_id)
        .await?;

    Ok(ids.into_iter().flatten().collect())
}

/// The user's saved forecast settings of the space's accounts, by account id.
///
/// # Errors
///
/// Fails when the settings can't be read.
pub async fn settings(user_id: Uuid, space_id: Uuid) -> laravel::Result<HashMap<Uuid, ForecastAccountSetting>> {
    let account_ids = Account::query()
        .filter(Account::user_id.eq(user_id) & Account::for_space(space_id) & Account::not_deleted())
        .pluck(Account::id)
        .await?;

    Ok(ForecastAccountSetting::query()
        .filter(ForecastAccountSetting::account_id.is_in(account_ids))
        .get()
        .await?
        .into_iter()
        .map(|setting| (setting.account_id, setting))
        .collect())
}

fn is_included(account: &Account, settings: &HashMap<Uuid, ForecastAccountSetting>) -> bool {
    settings
        .get(&account.id)
        .map_or_else(|| is_included_by_default(account.r#type), |setting| setting.included)
}

/// Every live account of the user in the space, in the user's order, as the accounts page lists
/// them.
async fn live(user_id: Uuid, space_id: Uuid) -> laravel::Result<Vec<Account>> {
    Account::query()
        .filter(
            Account::user_id.eq(user_id)
                & Account::for_space(space_id)
                & Account::not_deleted()
                & Account::not_archived(),
        )
        .order_by(Account::position)
        .order_by(Account::name)
        .get()
        .await
}

/// The accounts the forecast covers: what the user saved for an account decides, else its type.
///
/// # Errors
///
/// Fails when the accounts can't be read.
pub async fn included(
    user_id: Uuid,
    space_id: Uuid,
    settings: &HashMap<Uuid, ForecastAccountSetting>,
) -> laravel::Result<Vec<Account>> {
    Ok(live(user_id, space_id)
        .await?
        .into_iter()
        .filter(|account| is_included(account, settings))
        .collect())
}

/// One live account the page lets the user switch on and off (`ForecastAccounts::choices()`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountChoice {
    pub id: Uuid,
    pub name: String,
    pub r#type: AccountType,
    pub included: bool,
    pub projection_only: bool,
}

/// Every live account of the user in the space, whether the forecast covers it and whether as
/// projection only.
///
/// # Errors
///
/// Fails when the accounts or the settings can't be read.
pub async fn choices(user_id: Uuid, space_id: Uuid) -> laravel::Result<Vec<AccountChoice>> {
    let settings = settings(user_id, space_id).await?;

    Ok(live(user_id, space_id)
        .await?
        .into_iter()
        .map(|account| AccountChoice {
            included: is_included(&account, &settings),
            projection_only: is_projection_only(account.r#type),
            id: account.id,
            name: account.name,
            r#type: account.r#type,
        })
        .collect())
}

/// The balance trend of each account that only has a balance history: no transaction in the
/// `QUIET_DAYS` before the start, but balances on file. Each of the last `TREND_MONTHS` complete
/// months gives its month-end balance, the last one known on or before that day; a month with
/// nothing known yet is left out (`ForecastBalanceTrends::for()`).
///
/// # Errors
///
/// Fails when the transactions or the balances can't be read.
pub async fn balance_trends(accounts: &[Account], start: Date) -> laravel::Result<HashMap<Uuid, BalanceTrend>> {
    let ids: Vec<Uuid> = accounts.iter().map(|account| account.id).collect();
    let moved: HashSet<Uuid> = Transaction::query()
        .filter(
            Transaction::account_id.is_in(ids.clone())
                & Transaction::not_deleted()
                & Transaction::without_estimates()
                & Transaction::transaction_date.ge(start.saturating_sub(QUIET_DAYS.days())),
        )
        .pluck(Transaction::account_id)
        .await?
        .into_iter()
        .collect();
    let candidates: Vec<Uuid> = ids.into_iter().filter(|id| !moved.contains(id)).collect();
    if candidates.is_empty() {
        return Ok(HashMap::new());
    }

    let month_ends: Vec<Date> = (0..TREND_MONTHS)
        .map(|index| month_start(start, index - TREND_MONTHS).last_of_month())
        .collect();
    let mut lookup = BalanceLookup::for_accounts(&candidates, month_ends[0], start).await?;
    let mut trends = HashMap::new();

    for account_id in candidates {
        let mut balances = BTreeMap::new();
        for (index, day) in (0_i64..).zip(&month_ends) {
            if lookup.has_history_on(account_id, *day).await? {
                balances.insert(index, lookup.balance_at(account_id, *day));
            }
        }

        if !balances.is_empty() {
            trends.insert(account_id, trend::fit(&balances));
        }
    }

    Ok(trends)
}

/// A line the plan projects, with what the expander read from it.
#[derive(Clone, Debug)]
pub struct PlanItem {
    pub item: ForecastItem,
    pub expandable: ExpandableItem,
    /// Whether it is as the user is simulating it, not as it is stored.
    pub simulated: bool,
}

impl PlanItem {
    /// A stored line whose versions, by date, and overrides are loaded.
    #[must_use]
    pub fn stored(item: ForecastItem) -> Self {
        Self {
            expandable: ExpandableItem::from_model(&item),
            item,
            simulated: false,
        }
    }

    /// A stored line, reading its versions and overrides.
    ///
    /// # Errors
    ///
    /// Fails when they can't be read.
    pub async fn load(item: ForecastItem) -> laravel::Result<Self> {
        Ok(Self {
            expandable: ExpandableItem::load(item.id).await?,
            item,
            simulated: false,
        })
    }
}

/// What the forecast is worked out from (`Data\ForecastPlan`): the projector's input, the
/// per-category estimates and usual transfers behind its estimates and transfer occurrences, the
/// lines of the included accounts and the trends of the selected balance-only accounts.
#[derive(Clone, Debug)]
pub struct ForecastPlan {
    pub input: ProjectionInput,
    pub category_estimates: Vec<CategoryEstimate>,
    pub items: Vec<PlanItem>,
    pub transfer_estimates: Vec<TransferEstimate>,
    pub trends: HashMap<Uuid, BalanceTrend>,
}

impl ForecastPlan {
    /// What each occurrence is called, by the id it carries: a line's name, or "Payroll → Daily"
    /// for an estimated transfer.
    #[must_use]
    pub fn occurrence_names(&self) -> HashMap<String, String> {
        let mut names: HashMap<String, String> = self
            .items
            .iter()
            .map(|line| (line.item.id.to_string(), line.item.name.clone()))
            .collect();
        for estimate in &self.transfer_estimates {
            names.entry(estimate.key()).or_insert_with(|| estimate.label());
        }

        names
    }
}

/// The plan of the user's forecast in one space from `start` (`ForecastPlanBuilder::build()`).
/// Estimates are worked out over every included account, because a budget is split across them,
/// and only then narrowed to `account_ids` (every included account when `None`). A transfer counts
/// when either of its accounts is selected. `horizon_months` is at least 1: the page asks for the
/// month in progress plus 3, 6 or 12.
///
/// # Errors
///
/// Fails when anything the plan reads can't be read.
///
/// # Panics
///
/// When `horizon_months` is below 1.
pub async fn build(
    user: &User,
    space_id: Uuid,
    account_ids: Option<&[Uuid]>,
    horizon_months: i32,
    start: Date,
) -> laravel::Result<ForecastPlan> {
    build_simulating(user, space_id, account_ids, horizon_months, start, &[]).await
}

/// [`build`] with the lines as what the user is simulating leaves them: worked out as if they were
/// stored, in place of the stored ones with the same id, while their account is still in the
/// forecast.
///
/// # Errors
///
/// Fails when anything the plan reads can't be read.
///
/// # Panics
///
/// When `horizon_months` is below 1.
pub async fn build_simulating(
    user: &User,
    space_id: Uuid,
    account_ids: Option<&[Uuid]>,
    horizon_months: i32,
    start: Date,
    simulated: &[PlanItem],
) -> laravel::Result<ForecastPlan> {
    assert!(horizon_months >= 1, "a forecast spans at least one month");
    let settings = settings(user.id, space_id).await?;
    let included = included(user.id, space_id, &settings).await?;
    let included_ids: Vec<Uuid> = included.iter().map(|account| account.id).collect();
    let mut items = items(user.id, space_id, &included_ids).await?;
    items.retain(|line| simulated.iter().all(|simulated| simulated.item.id != line.item.id));
    items.extend(
        simulated
            .iter()
            .filter(|line| included_ids.contains(&line.item.account_id))
            .cloned(),
    );
    let expandables: Vec<&ExpandableItem> = items.iter().map(|line| &line.expandable).collect();
    let occurrences = expand(expandables, start, horizon_end(start, horizon_months));
    let item_categories: HashMap<String, Option<Uuid>> = items
        .iter()
        .map(|line| (line.item.id.to_string(), line.item.category_id))
        .collect();
    let category_estimates = estimates::estimate(
        user,
        space_id,
        &included,
        start,
        horizon_months,
        &occurrences,
        &item_categories,
    )
    .await?;
    let selected: Vec<Account> = included
        .iter()
        .filter(|account| account_ids.is_none_or(|ids| ids.contains(&account.id)))
        .cloned()
        .collect();
    let selected_ids: HashSet<Uuid> = selected.iter().map(|account| account.id).collect();
    let selected_strings: HashSet<String> = selected_ids.iter().map(Uuid::to_string).collect();
    let trends = balance_trends(&selected, start).await?;
    let category_estimates: Vec<CategoryEstimate> = category_estimates
        .into_iter()
        .filter(|estimate| selected_ids.contains(&estimate.account_id))
        .collect();
    let transfer_estimates: Vec<TransferEstimate> =
        transfers::estimate(user.id, space_id, &included, start, horizon_months)
            .await?
            .into_iter()
            .filter(|estimate| {
                selected_ids.contains(&estimate.from_account_id) || selected_ids.contains(&estimate.to_account_id)
            })
            .collect();
    let touches_selection = |occurrence: &Occurrence| {
        selected_strings.contains(&occurrence.account_id)
            || occurrence
                .destination_account_id
                .as_ref()
                .is_some_and(|destination| selected_strings.contains(destination))
    };
    let occurrences: Vec<Occurrence> = occurrences
        .into_iter()
        .filter(touches_selection)
        .chain(transfer_estimates.iter().filter_map(TransferEstimate::to_occurrence))
        .collect();

    Ok(ForecastPlan {
        input: ProjectionInput {
            accounts: projection_accounts(&selected, &settings, start, &trends).await?,
            occurrences,
            estimates: category_estimates
                .iter()
                .map(CategoryEstimate::to_monthly_estimate)
                .collect(),
            start_date: start,
            horizon_months,
        },
        category_estimates,
        items,
        transfer_estimates,
        trends,
    })
}

/// The lines that still project on the accounts, or into them, with their versions and overrides.
async fn items(user_id: Uuid, space_id: Uuid, account_ids: &[Uuid]) -> laravel::Result<Vec<PlanItem>> {
    let items = ForecastItem::query()
        .filter(
            ForecastItem::user_id.eq(user_id)
                & ForecastItem::for_space(space_id)
                & ForecastItem::not_deleted()
                & ForecastItem::projecting()
                & (ForecastItem::account_id.is_in(account_ids.to_vec())
                    | ForecastItem::destination_account_id.is_in(account_ids.to_vec())),
        )
        .with(ForecastItem::versions_by_date())
        .with(ForecastItem::overrides)
        .get()
        .await?;

    Ok(items.into_iter().map(PlanItem::stored).collect())
}

/// Each selected account from its balance at the start of `start`, with its rate, wanted minimum
/// and trend.
async fn projection_accounts(
    accounts: &[Account],
    settings: &HashMap<Uuid, ForecastAccountSetting>,
    start: Date,
    trends: &HashMap<Uuid, BalanceTrend>,
) -> laravel::Result<Vec<ProjectionAccount>> {
    let ids: Vec<Uuid> = accounts.iter().map(|account| account.id).collect();
    let balances = BalanceLookup::for_accounts(&ids, start, start).await?;

    Ok(accounts
        .iter()
        .map(|account| {
            let setting = settings.get(&account.id);
            let trend = trends.get(&account.id);
            ProjectionAccount {
                id: account.id.to_string(),
                opening_balance: balances.balance_at(account.id, start),
                annual_rate_bps: setting.and_then(|setting| setting.annual_rate_bps).map(i64::from),
                minimum_balance: setting.and_then(|setting| setting.minimum_balance),
                trend_slope: trend.and_then(|trend| trend.monthly_slope),
                trend_band: trend.and_then(|trend| trend.band),
            }
        })
        .collect())
}

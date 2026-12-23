//! `App\Services\Forecast\Data\ForecastContext`: every included account projected once in its own
//! currency, with its warnings over the months shown, which every view of the page reads from. Also
//! `ForecastAlertCauses` and `ForecastTransferSuggester`, which read the same projection.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde::Serialize;
use serde_json::{Value, json};

use crate::enums::{AccountType, ForecastFrequency};
use crate::models::{Account, User};
use crate::services::forecast::accounts::{is_liquid, is_projection_only};
use crate::services::forecast::alerts::{self, AlertSummary};
use crate::services::forecast::calendar::{month_from_key, month_key};
use crate::services::forecast::plan::{self, ForecastPlan, PlanItem};
use crate::services::forecast::projector::{AccountProjection, ProjectedMonth, ProjectionAccount, project};
use crate::services::forecast::trend::BalanceTrend;
use crate::support::money;

/// The months a user without Pro sees past the month in progress (`ForecastEditWindow::FREE_MONTHS`).
pub const FREE_MONTHS: i32 = 1;

/// Months of real history the chart shows before today's.
pub const PAST_MONTHS: i32 = 2;

/// The charges named as the cause of a problem month.
const CAUSE_LIMIT: usize = 2;

/// A suggested transfer is rounded up to this many major units.
const TRANSFER_ROUNDING_MAJOR_UNITS: f64 = 100.0;

#[derive(Clone)]
pub struct ForecastContext {
    pub user_id: Uuid,
    pub space_id: Uuid,
    pub user_currency: String,
    pub is_pro: bool,
    pub today: Date,
    pub included: Vec<Account>,
    pub plan: Arc<ForecastPlan>,
    pub projected: Arc<HashMap<Uuid, AccountProjection>>,
    pub visible_count: usize,
    pub thresholds: HashMap<Uuid, Option<i64>>,
    pub alerts: HashMap<Uuid, AlertSummary>,
}

/// An account as the page names it (`accountSummary()`).
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountSummary {
    pub id: Uuid,
    pub name: String,
    pub r#type: AccountType,
    pub currency_code: String,
    pub projection_only: bool,
    pub minimum_balance: Option<i64>,
    pub annual_rate_bps: Option<i64>,
    pub trend: Option<BalanceTrend>,
    pub alert_threshold: Option<i64>,
}

/// What the page suggests moving into a short account (`ForecastTransferSuggester::suggest()`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferSuggestion {
    pub from_account_id: Uuid,
    pub amount: i64,
    pub date: Date,
    pub month: String,
}

/// A charge behind a problem month, its amount positive.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AlertCause {
    pub name: String,
    pub amount: i64,
}

/// `ForecastAlertCauses::for()`: the two biggest charges of `month` (`Y-m`) on the account that
/// do not come every week or month, largest first, amounts positive; none without a month.
#[must_use]
pub fn causes_of(plan: &ForecastPlan, account_id: Uuid, month: Option<&str>) -> Vec<AlertCause> {
    let Some(month) = month else {
        return Vec::new();
    };
    let account_id = account_id.to_string();
    let items: HashMap<String, &crate::models::ForecastItem> = plan
        .items
        .iter()
        .map(|line| (line.item.id.to_string(), &line.item))
        .collect();
    let mut charges: Vec<(i64, String)> = plan
        .input
        .occurrences
        .iter()
        .filter(|occurrence| occurrence.account_id == account_id && occurrence.amount < 0)
        .filter(|occurrence| month_key(occurrence.date) == month)
        .filter_map(|occurrence| {
            let item = items.get(&occurrence.item_id)?;
            (!matches!(item.frequency, ForecastFrequency::Weekly | ForecastFrequency::Monthly))
                .then(|| (occurrence.amount, item.name.clone()))
        })
        .collect();
    charges.sort_by_key(|(amount, _)| *amount);

    charges
        .into_iter()
        .take(CAUSE_LIMIT)
        .map(|(amount, name)| AlertCause { name, amount: -amount })
        .collect()
}

impl ForecastContext {
    /// The included accounts' plan over the month in progress and `horizon` more, projected, with
    /// each account's threshold and warning over the months the user sees (`context()`), with the
    /// lines as a simulation leaves them, if any.
    ///
    /// # Errors
    ///
    /// Fails when the plan can't be read.
    pub async fn build(
        user: &User,
        space_id: Uuid,
        today: Date,
        included: Vec<Account>,
        horizon: i32,
        is_pro: bool,
        simulated: &[PlanItem],
    ) -> laravel::Result<Self> {
        let plan = plan::build_simulating(user, space_id, None, horizon + 1, today, simulated).await?;
        let projected: HashMap<Uuid, AccountProjection> = project(&plan.input)
            .accounts
            .into_iter()
            .map(|projection| (projection.account_id.parse().expect("an account id"), projection))
            .collect();
        let visible_count = 1 + usize::try_from(if is_pro { horizon } else { FREE_MONTHS.min(horizon) }).unwrap_or(0);
        let thresholds: HashMap<Uuid, Option<i64>> = included
            .iter()
            .map(|account| {
                let minimum = projected
                    .get(&account.id)
                    .and_then(|projection| projection.minimum_balance);
                (account.id, alerts::threshold(account.r#type, minimum))
            })
            .collect();
        let alerts = projected
            .iter()
            .map(|(id, projection)| {
                let shown = &projection.months[..visible_count.min(projection.months.len())];
                (*id, alerts::evaluate(shown, thresholds.get(id).copied().flatten()))
            })
            .collect();

        Ok(Self {
            user_id: user.id,
            space_id,
            user_currency: user.currency_code.clone(),
            is_pro,
            today,
            included,
            plan: Arc::new(plan),
            projected: Arc::new(projected),
            visible_count,
            thresholds,
            alerts,
        })
    }

    /// The same forecast over fewer of its accounts, as "Available money" reads it: each account
    /// keeps its projection, only what is counted together changes (`narrowedTo()`).
    #[must_use]
    pub fn narrowed_to(&self, accounts: Vec<Account>) -> Self {
        let ids: HashSet<Uuid> = accounts.iter().map(|account| account.id).collect();

        Self {
            included: accounts,
            alerts: self
                .alerts
                .iter()
                .filter(|(id, _)| ids.contains(id))
                .map(|(id, alert)| (*id, alert.clone()))
                .collect(),
            ..self.clone()
        }
    }

    pub fn months(&self, account_id: Uuid) -> &[ProjectedMonth] {
        &self.projected[&account_id].months
    }

    pub fn visible_months(&self, account_id: Uuid) -> &[ProjectedMonth] {
        let months = self.months(account_id);
        &months[..self.visible_count.min(months.len())]
    }

    pub fn locked_months(&self, account_id: Uuid) -> &[ProjectedMonth] {
        let months = self.months(account_id);
        &months[self.visible_count.min(months.len())..]
    }

    pub fn threshold(&self, account_id: Uuid) -> Option<i64> {
        self.thresholds.get(&account_id).copied().flatten()
    }

    pub fn account_summary(&self, account: &Account) -> AccountSummary {
        AccountSummary {
            id: account.id,
            name: account.name.clone(),
            r#type: account.r#type,
            currency_code: account.currency_code.clone(),
            projection_only: is_projection_only(account.r#type),
            minimum_balance: self.projected[&account.id].minimum_balance,
            annual_rate_bps: self.projection_account(account.id).annual_rate_bps,
            trend: self.trend(account.id),
            alert_threshold: self.threshold(account.id),
        }
    }

    /// The account's balance trend as the page shows it, or `None` when it is projected from its
    /// movements, or from its yearly rate for lack of a line.
    pub fn trend(&self, account_id: Uuid) -> Option<BalanceTrend> {
        let trend = self.plan.trends.get(&account_id)?;
        let has_rate = self.projection_account(account_id).annual_rate_bps.unwrap_or(0) != 0;

        (trend.is_projected() || !has_rate).then_some(*trend)
    }

    pub fn projection_account(&self, account_id: Uuid) -> &ProjectionAccount {
        let id = account_id.to_string();
        self.plan
            .input
            .accounts
            .iter()
            .find(|account| account.id == id)
            .expect("every included account is projected")
    }

    /// What to move into `account` so its months shown stay above its threshold, and from which
    /// account in the same currency, liquid, that can give it over the months it is short until the
    /// last one shown and stay above its own; the one with the most room, the first on a tie.
    pub fn transfer_suggestion(&self, account: &Account) -> Option<TransferSuggestion> {
        let months = self.visible_months(account.id);
        let threshold = self.threshold(account.id)?;
        let short: Vec<&ProjectedMonth> = months.iter().filter(|month| month.min < threshold).collect();
        let first = short.first()?.month.clone();
        let lowest = short.iter().map(|month| month.min).min()?;
        let amount = rounded_up(threshold - lowest, &account.currency_code);
        let last = months.last()?.month.as_str();

        let mut lender: Option<(Uuid, i64)> = None;
        for other in &self.included {
            if other.id == account.id || other.currency_code != account.currency_code || !is_liquid(other.r#type) {
                continue;
            }
            let room = headroom(
                self.months(other.id),
                &first,
                last,
                self.threshold(other.id).unwrap_or(0),
            );
            if room >= amount && lender.is_none_or(|(_, best)| room > best) {
                lender = Some((other.id, room));
            }
        }

        lender.map(|(from_account_id, _)| TransferSuggestion {
            from_account_id,
            amount,
            date: self.today.max(month_from_key(&first)),
            month: first,
        })
    }
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "PHP divides and rounds up in floats"
)]
fn rounded_up(deficit: i64, currency: &str) -> i64 {
    let unit = money::to_minor(TRANSFER_ROUNDING_MAJOR_UNITS, currency);

    ((deficit as f64 / unit as f64).ceil() * unit as f64) as i64
}

/// How much an account can give over the months from `first` to `last` and stay above `threshold`.
fn headroom(months: &[ProjectedMonth], first: &str, last: &str, threshold: i64) -> i64 {
    months
        .iter()
        .filter(|month| month.month.as_str() >= first && month.month.as_str() <= last)
        .map(|month| month.min)
        .min()
        .map_or(0, |min| min - threshold)
}

/// Adds `more`'s keys to `object`, as PHP's spread does.
pub fn extend(object: &mut Value, more: Value) {
    if let (Value::Object(object), Value::Object(more)) = (object, more) {
        object.extend(more);
    }
}

/// The last month's close and its range.
///
/// # Panics
///
/// Without months: the month in progress is always there.
pub fn period_end(months: &[ProjectedMonth]) -> Value {
    let last = months.last().expect("at least the month in progress");

    json!({ "month": last.month, "close": last.close, "band": last.band })
}

/// The lowest point, the first of equals.
///
/// # Panics
///
/// Without months: the month in progress is always there.
pub fn lowest_point(months: &[ProjectedMonth]) -> Value {
    let lowest = months
        .iter()
        .min_by_key(|month| month.min)
        .expect("at least the month in progress");

    json!({ "month": lowest.month, "min": lowest.min, "minDate": lowest.min_date })
}

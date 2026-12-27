//! The budget commands of `app/Console/Commands`.

use std::collections::{BTreeMap, HashMap};

use laravel::console::{Console, command};
use laravel::str::Uuid;
use laravel::stream::TryStreamExt;

use laravel::model::Relation;

use crate::currencies;
use crate::models::concerns::SoftDeletes;
use crate::models::{Budget, BudgetPeriod, BudgetTransaction, Label, Transaction, User};
use crate::services::budget_periods;
use crate::services::budget_transactions::{self, BudgetTransactions, SnapshotScope};
use crate::support::money::{number_format, to_major};

/// How far ahead of the owner's today the chain is kept (`PERIODS_KEPT_AHEAD`).
const PERIODS_KEPT_AHEAD: u64 = 2;

/// Generate upcoming budget periods and close completed ones.
///
/// Every running budget gets a period covering its owner's today when it has none (anchored on
/// today, so a long-dead chain restarts there), has its ended periods closed oldest first, which
/// rolls their leftovers forward, and is topped up to two periods ahead.
// @parity command:budgets:generate-periods
#[command("budgets:generate-periods")]
pub async fn generate_budget_periods(console: &mut Console) -> laravel::Result<()> {
    console.info("Generating budget periods...");
    let (mut generated, mut closed) = (0, 0);

    let mut pages = Budget::query()
        .filter(Budget::active())
        .order_by(Budget::id)
        .with(Budget::user)
        .chunk(100);
    while let Some(budgets) = pages.try_next().await? {
        for mut budget in budgets {
            let today = budget.owner_today();

            if budget.current_period().await?.is_none() {
                budget_periods::generate_period(&mut budget, None, Some(today), false).await?;
                generated += 1;
                console.info(format!("Generated initial period for budget: {}", budget.name));
            }

            let ended = BudgetPeriod::query()
                .filter(BudgetPeriod::budget_id.eq(budget.id) & BudgetPeriod::end_date.lt(today))
                .order_by(BudgetPeriod::start_date)
                .get()
                .await?;
            for period in &ended {
                budget_periods::close_period(&mut budget, period).await?;
                closed += 1;
            }

            let ahead = budget
                .periods()
                .filter(BudgetPeriod::start_date.gt(today))
                .count()
                .await?;
            if ahead < PERIODS_KEPT_AHEAD {
                budget_periods::generate_period(&mut budget, None, None, false).await?;
                generated += 1;
            }
        }
    }

    console.info(format!("Generated {generated} new periods"));
    console.info(format!("Closed {closed} completed periods"));

    Ok(())
}

/// Re-derive every budget assignment of the labeled transactions sitting in a catch-all budget,
/// which used to absorb them even when another budget tracked their label.
///
/// Silent: these are historical assignments, so a limit email would announce a threshold the user
/// crossed weeks ago.
// @parity command:budgets:reassign-labeled
#[command("budgets:reassign-labeled")]
pub async fn reassign_labeled_budget_transactions(
    /// Filter by user email address
    #[arg(long)]
    user: Option<String>,
    /// Preview what would be reassigned without making changes
    #[arg(long)]
    dry_run: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    if dry_run {
        console.warn("DRY RUN — no changes will be saved.");
    }
    let user_id = match Scope::by_email(user.as_deref(), console).await?.user_id() {
        Ok(user_id) => user_id,
        Err(code) => return Ok(code),
    };

    let in_a_catch_all = || {
        let mut filter = Transaction::not_deleted()
            & Transaction::labels.exists_where(Label::not_deleted())
            & Transaction::budget_transactions.exists_where(BudgetTransaction::budget_period.exists_where(
                BudgetPeriod::budget.exists_where(Budget::not_deleted() & Budget::is_catch_all.eq(true)),
            ));
        if let Some(user_id) = user_id {
            filter &= Transaction::user_id.eq(user_id);
        }
        filter
    };
    let checked = Transaction::query().filter(in_a_catch_all()).count().await?;
    if dry_run {
        console.info(format!(
            "{checked} labeled transaction(s) in a catch-all budget would be re-derived."
        ));
        return Ok(0);
    }

    let ids = Transaction::query()
        .filter(in_a_catch_all())
        .order_by(Transaction::id)
        .pluck(Transaction::id)
        .await?;
    let mut service = BudgetTransactions::default();
    for chunk in ids.chunks(200) {
        let transactions = Transaction::query()
            .filter(Transaction::id.is_in(chunk.to_vec()))
            .order_by(Transaction::id)
            .with((Transaction::labels, Transaction::account))
            .get()
            .await?;
        service.assign_transactions(transactions, false).await?;
    }
    let left = Transaction::query().filter(in_a_catch_all()).count().await?;
    let moved = i128::from(checked) - i128::from(left);
    console.info(format!(
        "{checked} labeled transaction(s) re-derived, {moved} moved out of a catch-all budget."
    ));

    Ok(0)
}

/// Re-derive every period of the running catch-all budgets, which used to keep the expenses a
/// budget created, deleted or archived later should have taken or given back, after dropping what
/// archived budgets still hold from their archive day on.
// @parity command:budgets:rebuild-catch-all
#[command("budgets:rebuild-catch-all")]
pub async fn rebuild_catch_all_budgets(
    /// Only rebuild the catch-all budgets of the user with this email address
    #[arg(long)]
    user: Option<String>,
    /// Report what would change without making changes
    #[arg(long)]
    dry_run: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let user_id = match Scope::by_email(user.as_deref(), console).await?.user_id() {
        Ok(user_id) => user_id,
        Err(code) => return Ok(code),
    };
    let verb = if dry_run { "would be" } else { "were" };
    let of_user = |filter: laravel::db::Condition| match user_id {
        Some(user_id) => filter & Budget::user_id.eq(user_id),
        None => filter,
    };

    // First, so the catch-all rebuild below picks up what they let go of.
    let mut released_from_archived = 0;
    let archived = Budget::query()
        .filter(of_user(
            Budget::not_deleted() & Budget::archived_at.is_not_null() & Budget::is_catch_all.eq(false),
        ))
        .order_by(Budget::id)
        .get()
        .await?;
    for budget in &archived {
        released_from_archived += if dry_run {
            BudgetTransactions::count_from_archive_day(budget).await?
        } else {
            BudgetTransactions::release_from_archive_day(budget).await?
        };
    }
    console.info(format!(
        "{released_from_archived} transaction(s) dated from an archive day on {verb} dropped from archived budgets."
    ));

    // An archived catch-all keeps what it counted, like any archived budget.
    let periods = BudgetPeriod::query()
        .filter(BudgetPeriod::budget.exists_where(of_user(Budget::active() & Budget::is_catch_all.eq(true))))
        .order_by(BudgetPeriod::id)
        .get()
        .await?;
    let (mut released, mut absorbed) = (0, 0);
    let mut service = BudgetTransactions::default();
    for period in &periods {
        let (out, into) = if dry_run {
            BudgetTransactions::catch_all_drift(period).await?
        } else {
            let (out, into) = service.rebuild_catch_all_period(period).await?;
            (usize::try_from(out)?, into)
        };
        released += out;
        absorbed += into;
    }
    console.info(format!(
        "{} catch-all period(s) checked: {released} transaction(s) {verb} released, {absorbed} {verb} absorbed.",
        periods.len()
    ));

    Ok(0)
}

/// Convert to the user's currency the budget rows of transactions booked in another currency,
/// which used to be stored as booked, so budgets add up like the cashflow. Silent: no budget
/// email is sent.
// @parity command:budgets:resnapshot-foreign-currency
#[command("budgets:resnapshot-foreign-currency")]
pub async fn resnapshot_foreign_currency_budgets(
    /// Only repair the budget rows of the user with this id
    #[arg(long)]
    user: Option<String>,
    /// Write the changes (without it, only report what would change)
    #[arg(long)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let user_id = match Scope::by_id(user.as_deref(), console).await?.user_id() {
        Ok(user_id) => user_id,
        Err(code) => return Ok(code),
    };
    if !force {
        console.warn("DRY RUN — no changes will be saved. Pass --force to write them.");
    }

    let mut service = BudgetTransactions::default();
    let ids = budget_transactions::foreign_currency_snapshot_ids(&SnapshotScope::User(user_id)).await?;
    let mut changes: Vec<(Uuid, Tally)> = Vec::new();
    let mut tally_of: HashMap<Uuid, usize> = HashMap::new();
    for chunk in ids.chunks(budget_transactions::CHUNK_SIZE) {
        for (mut row, amount) in service.stale_snapshots(chunk).await? {
            let owner = &row.transaction.user;
            let index = *tally_of.entry(owner.id).or_insert_with(|| {
                changes.push((owner.id, Tally::in_currency(&owner.currency_code)));
                changes.len() - 1
            });
            changes[index].1.record(row.budget_period_id, amount - row.amount);
            console.verbose(format!(
                "Budget period {}, transaction {} ({}): {} → {amount} (minor units)",
                row.budget_period_id, row.transaction_id, row.transaction.transaction_date, row.amount
            ));
            if force {
                laravel::model::update!(row { amount }).await?;
            }
        }
    }

    report_resnapshot(&changes, force, console);

    let changed_periods: Vec<Uuid> = changes
        .iter()
        .flat_map(|(_, tally)| {
            tally
                .periods
                .iter()
                .filter(|(_, delta)| **delta != 0)
                .map(|(id, _)| *id)
        })
        .collect();
    let reset = if changed_periods.is_empty() {
        0
    } else if force {
        budget_transactions::reset_limit_alerts(BudgetPeriod::id.is_in(changed_periods)).await?
    } else {
        BudgetPeriod::query()
            .filter(budget_transactions::with_limit_alerts_sent(
                BudgetPeriod::id.is_in(changed_periods),
            ))
            .count()
            .await?
    };
    let verb = if force { "were" } else { "would be" };
    console.info(format!("Limit alert flags {verb} reset on {reset} budget period(s)."));

    Ok(0)
}

/// A user's changes: each touched period's spending delta, in their currency.
#[derive(Default)]
struct Tally {
    currency: String,
    rows: usize,
    periods: BTreeMap<Uuid, i64>,
    delta: i64,
}

impl Tally {
    fn in_currency(currency: &str) -> Self {
        Self {
            currency: currency.to_owned(),
            ..Self::default()
        }
    }

    fn record(&mut self, period_id: Uuid, delta: i64) {
        self.rows += 1;
        *self.periods.entry(period_id).or_default() += delta;
        self.delta += delta;
    }
}

fn report_resnapshot(changes: &[(Uuid, Tally)], force: bool, console: &mut Console) {
    let verb = if force { "were" } else { "would be" };
    if changes.is_empty() {
        console.info(format!(
            "0 budget row(s) {verb} rewritten: every foreign-currency row already holds its converted amount."
        ));
        return;
    }

    console.table(
        ["User", "Currency", "Rows", "Periods", "Spending delta"],
        changes.iter().map(|(user_id, tally)| {
            [
                user_id.to_string(),
                tally.currency.to_ascii_uppercase(),
                tally.rows.to_string(),
                tally.periods.len().to_string(),
                signed_amount(tally.delta, &tally.currency),
            ]
        }),
    );

    let rows: usize = changes.iter().map(|(_, tally)| tally.rows).sum();
    let periods: usize = changes.iter().map(|(_, tally)| tally.periods.len()).sum();
    let mut by_currency: Vec<(String, i64)> = Vec::new();
    for (_, tally) in changes {
        let currency = tally.currency.to_ascii_uppercase();
        match by_currency.iter_mut().find(|(code, _)| *code == currency) {
            Some((_, delta)) => *delta += tally.delta,
            None => by_currency.push((currency, tally.delta)),
        }
    }
    let deltas: Vec<String> = by_currency
        .iter()
        .map(|(currency, delta)| signed_amount(*delta, currency))
        .collect();
    console.info(format!(
        "{rows} budget row(s) across {} user(s) and {periods} budget period(s) {verb} rewritten. Spending delta: {}.",
        changes.len(),
        deltas.join(", ")
    ));
}

/// A signed amount in major units with the currency's own decimals, ungrouped: `-18.43 EUR`,
/// `+1500 COP` (`formatAmount()`).
fn signed_amount(amount: i64, currency: &str) -> String {
    let number = number_format(to_major(amount, currency), currencies::decimals_of(currency)).replace(',', "");
    let sign = if amount > 0 { "+" } else { "" };

    format!("{sign}{number} {}", currency.to_ascii_uppercase())
}

/// Whose rows a command with a `--user` option works on.
enum Scope {
    Everyone,
    User(Uuid),
    /// `--user` names no user; the error is already written.
    Unknown,
}

impl Scope {
    /// The user `--user` names by email.
    async fn by_email(email: Option<&str>, console: &mut Console) -> laravel::Result<Self> {
        let Some(email) = email.filter(|email| !email.is_empty()) else {
            return Ok(Self::Everyone);
        };
        let user_id = User::query()
            .filter(User::email.eq(email) & User::not_deleted())
            .value(User::id)
            .await?;

        Ok(user_id.map_or_else(
            || {
                console.error(format!("User with email '{email}' not found."));
                Self::Unknown
            },
            Self::User,
        ))
    }

    /// The user `--user` names by id.
    async fn by_id(id: Option<&str>, console: &mut Console) -> laravel::Result<Self> {
        let Some(id) = id.filter(|id| !id.is_empty()) else {
            return Ok(Self::Everyone);
        };
        if let Ok(user_id) = id.parse::<Uuid>()
            && User::query()
                .filter(User::id.eq(user_id) & User::not_deleted())
                .exists()
                .await?
        {
            return Ok(Self::User(user_id));
        }
        console.error(format!("User with id '{id}' not found."));

        Ok(Self::Unknown)
    }

    /// The user's id, `None` for everyone; `Err` with the exit code for an unknown user.
    fn user_id(self) -> Result<Option<Uuid>, u8> {
        match self {
            Self::Everyone => Ok(None),
            Self::User(user_id) => Ok(Some(user_id)),
            Self::Unknown => Err(1),
        }
    }
}

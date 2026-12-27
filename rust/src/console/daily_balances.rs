//! `banking:repair-daily-balances`: a one-off repair of the daily balances the Enable Banking sync
//! stored wrong until #1905, for banks that list a day's transactions newest first. It works each
//! day's closing balance out again from what the bank sent (`transactions.raw_data`) and is
//! idempotent, so a second run changes nothing.

use std::collections::HashMap;

use indexmap::IndexMap;
use laravel::console::{Console, command};
use laravel::db::{self, FromRow};
use laravel::model::update;
use laravel::str::Uuid;
use laravel::time::civil::Date;
use serde_json::Value;

use super::php_output;
use crate::enums::{BankingProvider, TransactionSource};
use crate::models::AccountBalance;
use crate::services::banking::closing_balance::{Movement, ProvenDay, proven_closings};
use crate::services::banking::transaction_settlement::is_unsettled;
use crate::services::banking::transaction_sync::movement;
use crate::support::money;

/// Repair the daily balances the Enable Banking sync stored wrong, a dry run unless --apply is given
#[command("banking:repair-daily-balances")]
pub async fn repair_daily_balances(
    /// Write the repaired balances instead of only counting them
    #[arg(long)]
    apply: bool,
    /// Only this account, listing each of its days
    #[arg(long)]
    account: Option<Uuid>,
    console: &mut Console,
) -> laravel::Result<u8> {
    let accounts = accounts(account).await?;
    if accounts.is_empty() {
        php_output::warn(
            console,
            "No account to check: it must come from Enable Banking, not be linked or deleted, and have transactions with a balance.",
        );
        return Ok(u8::from(account.is_some()));
    }

    let today = laravel::now().date();
    let mut banks: IndexMap<(String, String), Tally> = IndexMap::new();
    let (mut to_fix, mut fixed) = (0, 0);
    for synced in &accounts {
        let days = checked_days(synced, today).await?;
        if account.is_some() {
            print_days(console, synced, &days);
        }
        banks
            .entry((synced.bank.clone(), synced.currency_code.clone()))
            .or_default()
            .add(&days);
        for day in &days {
            if let Some((stored, closing)) = day.fix() {
                to_fix += 1;
                if apply && fix(stored, closing).await? {
                    fixed += 1;
                }
            }
        }
    }

    print_banks(console, &banks);
    if apply {
        php_output::info(console, &format!("Fixed {fixed} of {to_fix} day(s)."));
        if fixed < to_fix {
            php_output::warn(
                console,
                &format!("{} changed while this ran and were left as they are.", to_fix - fixed),
            );
        }
    } else {
        php_output::info(
            console,
            &format!("Dry run: nothing was written. {to_fix} day(s) to fix with --apply."),
        );
    }

    Ok(0)
}

/// An account whose daily balances the Enable Banking sync stores.
#[derive(FromRow)]
struct SyncedAccount {
    id: Uuid,
    currency_code: String,
    /// Whether the bank still syncs it. Once it doesn't, the user's own transactions move its
    /// balances, the derived ones included.
    connected: bool,
    bank: String,
}

/// The accounts to check, or only the one asked for: those with an Enable Banking transaction the
/// bank gave a balance after, disconnected since or not. A linked account stores no daily balances.
async fn accounts(only: Option<Uuid>) -> laravel::Result<Vec<SyncedAccount>> {
    let (provider, source) = (BankingProvider::EnableBanking, TransactionSource::EnableBanking);

    db::query!(
        "SELECT accounts.id, accounts.currency_code, accounts.banking_connection_id IS NOT NULL AS connected,
                COALESCE(banks.name, banking_connections.aspsp_name, 'Unknown bank') AS bank
           FROM accounts
           LEFT JOIN banks ON banks.id = accounts.bank_id
           LEFT JOIN banking_connections ON banking_connections.id = accounts.banking_connection_id
          WHERE accounts.deleted_at IS NULL AND accounts.linked_at IS NULL
            AND ({only} IS NULL OR accounts.id = {only})
            AND (banking_connections.id IS NULL OR banking_connections.provider = {provider})
            AND EXISTS (SELECT 1 FROM transactions
                         WHERE transactions.account_id = accounts.id AND transactions.source = {source}
                           AND JSON_TYPE(JSON_EXTRACT(raw_data, '$.balance_after_transaction.amount')) <> 'NULL')
          ORDER BY bank, accounts.currency_code, accounts.id"
    )
    .select_as()
    .await
}

/// What a day's stored balance is next to the one its transactions prove.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Verdict {
    Right,
    /// A stated balance that is the one after another of the day's transactions: the sync's bug.
    FixStated,
    /// A balance the app computed, which the bank's own figure replaces.
    FixDerived,
    /// Any other balance, which may be the user's.
    LeftAlone,
    /// No balance is stored.
    Missing,
    NotProvable,
}

impl Verdict {
    const fn label(self) -> &'static str {
        match self {
            Self::Right => "already right",
            Self::FixStated => "to fix",
            Self::FixDerived => "to fix (derived)",
            Self::LeftAlone => "different, left alone",
            Self::Missing => "no balance stored",
            Self::NotProvable => "not provable",
        }
    }
}

struct CheckedDay {
    day: Date,
    stored: Option<StoredBalance>,
    closing: Option<i64>,
    verdict: Verdict,
}

impl CheckedDay {
    fn new(proven: &ProvenDay, stored: Option<StoredBalance>, connected: bool) -> Self {
        let verdict = match (proven.closing, &stored) {
            (None, _) => Verdict::NotProvable,
            (Some(_), None) => Verdict::Missing,
            (Some(closing), Some(stored)) if stored.balance == closing => Verdict::Right,
            (Some(_), Some(stored)) if stored.derived && connected => Verdict::FixDerived,
            (Some(_), Some(stored)) if !stored.derived && proven.balances_after.contains(&stored.balance) => {
                Verdict::FixStated
            }
            (Some(_), Some(_)) => Verdict::LeftAlone,
        };

        Self {
            day: proven.day,
            stored,
            closing: proven.closing,
            verdict,
        }
    }

    /// The balance to replace and the closing balance to replace it with.
    fn fix(&self) -> Option<(&StoredBalance, i64)> {
        matches!(self.verdict, Verdict::FixStated | Verdict::FixDerived)
            .then(|| self.stored.as_ref().zip(self.closing))
            .flatten()
    }
}

/// The account's days before `today` with a transaction the bank gave a balance after.
async fn checked_days(account: &SyncedAccount, today: Date) -> laravel::Result<Vec<CheckedDay>> {
    let proven = proven_closings(&movements(account).await?);
    let mut stored = stored_balances(account.id).await?;

    Ok(proven
        .iter()
        .filter(|proven| proven.day < today && !proven.balances_after.is_empty())
        .map(|proven| CheckedDay::new(proven, stored.remove(&proven.day), account.connected))
        .collect())
}

/// The parts of a stored payload that say how it moved the balance.
#[derive(FromRow)]
struct StoredPayload {
    /// The day the row is on, or was before the user moved it.
    row_day: Date,
    payload: Value,
}

impl StoredPayload {
    /// The movement as the bank sent it. One whose payload doesn't tell all of it (no payload, no
    /// readable date, not settled yet) has no balance, so its day proves nothing.
    fn movement(&self, currency: &str) -> Movement {
        let has_date = ["booking_date", "transaction_date", "value_date"]
            .iter()
            .any(|date| !self.payload[date].is_null());
        match movement(&self.payload, currency) {
            Ok(movement) if has_date && !is_unsettled(&self.payload) => movement,
            Ok(movement) if has_date => Movement {
                balance_after: None,
                ..movement
            },
            _ => Movement {
                day: self.row_day,
                amount: 0,
                balance_after: None,
            },
        }
    }
}

/// Every transaction the bank sent for the account, deleted ones too: its balance counted them. A
/// split's parts carry no payload; the original, deleted by the split, does.
async fn movements(account: &SyncedAccount) -> laravel::Result<Vec<Movement>> {
    let (account_id, source) = (account.id, TransactionSource::EnableBanking);
    let payloads: Vec<StoredPayload> = db::query!(
        "SELECT COALESCE(source_date, transaction_date) AS row_day,
                JSON_OBJECT(
                    'status', JSON_EXTRACT(raw_data, '$.status'),
                    'booking_date', JSON_EXTRACT(raw_data, '$.booking_date'),
                    'transaction_date', JSON_EXTRACT(raw_data, '$.transaction_date'),
                    'value_date', JSON_EXTRACT(raw_data, '$.value_date'),
                    'transaction_amount', JSON_EXTRACT(raw_data, '$.transaction_amount'),
                    'credit_debit_indicator', JSON_EXTRACT(raw_data, '$.credit_debit_indicator'),
                    'balance_after_transaction', JSON_EXTRACT(raw_data, '$.balance_after_transaction')
                ) AS payload
           FROM transactions
          WHERE account_id = {account_id} AND source = {source} AND split_parent_id IS NULL"
    )
    .select_as()
    .await?;

    Ok(payloads
        .iter()
        .map(|payload| payload.movement(&account.currency_code))
        .collect())
}

#[derive(FromRow)]
struct StoredBalance {
    id: Uuid,
    balance_date: Date,
    balance: i64,
    derived: bool,
}

async fn stored_balances(account_id: Uuid) -> laravel::Result<HashMap<Date, StoredBalance>> {
    let balances = db::table("account_balances")
        .select(["id", "balance_date", "balance", "derived"])
        .filter(AccountBalance::account_id.eq(account_id))
        .get::<StoredBalance>()
        .await?;

    Ok(balances
        .into_iter()
        .map(|balance| (balance.balance_date, balance))
        .collect())
}

/// Stores the closing balance as the bank's word, unless the row changed since it was read.
async fn fix(stored: &StoredBalance, closing: i64) -> laravel::Result<bool> {
    let unchanged = AccountBalance::id.eq(stored.id)
        & AccountBalance::balance.eq(stored.balance)
        & AccountBalance::derived.eq(stored.derived);
    let updated = update!(AccountBalance::query().filter(unchanged) {
        balance: closing,
        derived: false,
    })
    .await?;

    Ok(updated > 0)
}

/// A bank's days in one currency, whose amounts can be added up.
#[derive(Default)]
struct Tally {
    accounts: usize,
    days: usize,
    verdicts: HashMap<Verdict, usize>,
    /// How far each balance to fix is from its closing balance, added up, and the furthest.
    total_difference: u128,
    largest_difference: u64,
}

impl Tally {
    fn add(&mut self, days: &[CheckedDay]) {
        self.accounts += 1;
        self.days += days.len();
        for day in days {
            *self.verdicts.entry(day.verdict).or_default() += 1;
            if let Some((stored, closing)) = day.fix() {
                let difference = stored.balance.abs_diff(closing);
                self.total_difference += u128::from(difference);
                self.largest_difference = self.largest_difference.max(difference);
            }
        }
    }

    fn count(&self, verdict: Verdict) -> usize {
        self.verdicts.get(&verdict).copied().unwrap_or_default()
    }

    /// The average and the largest difference of the balances to fix, if there are any.
    fn differences(&self, currency: &str) -> [String; 2] {
        let to_fix = self.count(Verdict::FixStated) + self.count(Verdict::FixDerived);
        if to_fix == 0 {
            return ["-".to_owned(), "-".to_owned()];
        }
        let average = i64::try_from(self.total_difference / to_fix as u128).unwrap_or(i64::MAX);
        let largest = i64::try_from(self.largest_difference).unwrap_or(i64::MAX);

        [average, largest].map(|difference| money::format(difference, currency))
    }
}

fn print_banks(console: &mut Console, banks: &IndexMap<(String, String), Tally>) {
    let rows: Vec<Vec<String>> = banks
        .iter()
        .map(|((bank, currency), tally)| {
            let mut row = vec![
                bank.clone(),
                currency.clone(),
                tally.accounts.to_string(),
                tally.days.to_string(),
            ];
            row.extend(
                [
                    Verdict::Right,
                    Verdict::FixStated,
                    Verdict::FixDerived,
                    Verdict::LeftAlone,
                    Verdict::Missing,
                    Verdict::NotProvable,
                ]
                .map(|verdict| tally.count(verdict).to_string()),
            );
            row.extend(tally.differences(currency));
            row
        })
        .collect();

    php_output::table(
        console,
        [
            "Bank",
            "Currency",
            "Accounts",
            "Days checked",
            "Already right",
            "To fix",
            "To fix (derived)",
            "Different, left alone",
            "No balance stored",
            "Not provable",
            "Average difference",
            "Largest difference",
        ],
        &rows,
    );
}

fn print_days(console: &mut Console, account: &SyncedAccount, days: &[CheckedDay]) {
    let amount = |amount: Option<i64>| {
        amount.map_or_else(
            || "-".to_owned(),
            |amount| money::format(amount, &account.currency_code),
        )
    };
    let rows: Vec<[String; 4]> = days
        .iter()
        .map(|day| {
            [
                day.day.to_string(),
                amount(day.stored.as_ref().map(|stored| stored.balance)),
                amount(day.closing),
                day.verdict.label().to_owned(),
            ]
        })
        .collect();

    php_output::table(console, ["Day", "Stored balance", "Closing balance", "Result"], &rows);
}

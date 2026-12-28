//! `App\Services\Banking\TransactionSyncService`: importing an Enable Banking account's
//! transactions, deduplicated, with the balance the bank reports after each one.

use std::collections::HashSet;

use laravel::db::{self, FromRow};
use laravel::model::{create, update};
use laravel::time::civil::Date;
use serde_json::Value;

use super::BankingError;
use super::closing_balance::{self, Movement};
use super::enable_banking::EnableBankingProvider;
use super::transaction_description::{self, counterparties};
use super::transaction_fingerprint::{self, string};
use super::transaction_settlement::is_unsettled;
use crate::enums::TransactionSource;
use crate::events::TransactionCreated;
use crate::models::{Account, AccountBalance, Transaction};
use crate::support::money;
use crate::support::loose_casts::{self, as_decoded_array};

/// The lookback windows, in days back from the window's end, tried widest first when the bank
/// refuses the one asked for as too wide. Past the last one the account is skipped.
const WRONG_PERIOD_LOOKBACK_DAYS: [i64; 3] = [90, 30, 7];

/// What one sync asks of the bank for an account.
#[derive(Clone, Debug)]
pub struct SyncWindow<'a> {
    /// `Y-m-d`, the first day asked for.
    pub date_from: String,
    /// `Y-m-d`, the last day asked for.
    pub date_to: &'a str,
    /// `longest` asks the bank for everything it holds, overriding `date_from`.
    pub strategy: Option<&'a str>,
    /// Whether the balance each day closed on, after its transactions, is kept as that day's balance.
    pub save_daily_balances: bool,
    /// The day this run stored the bank's own balance on, which the transactions' balances leave
    /// as it is: a later run, with its own balance, may still close the day.
    pub bank_balance_day: Option<Date>,
    /// How many pages the run may fetch, for banks that meter a consent so tightly that paging to
    /// the end spends the allowance the rest of the sync needs. `usize::MAX` pages to the end.
    pub page_budget: usize,
}

/// Imports the transactions the bank holds for `account` in the window, and returns how many are
/// new. An account the sync doesn't key (no external id) imports nothing.
///
/// When the bank refuses the window as too wide, the account starts over from its first page with
/// a narrower one, so the user still gets what the bank will serve. The page budget counts every
/// page of the run, those of a refused window included. A run the budget cuts short leaves a marker
/// where it stopped, `transactions_paginate_before`, which the next one resumes from.
///
/// # Errors
///
/// The provider's failure (a [`BankingError`], the last refused window's included), a payload PHP
/// can't read, or a failed query.
pub async fn sync(
    provider: &EnableBankingProvider,
    account: &mut Account,
    window: SyncWindow<'_>,
) -> laravel::Result<usize> {
    let Some(external_id) = account
        .external_account_id
        .clone()
        .filter(|id| !id.is_empty() && id != "0")
    else {
        return Ok(0);
    };
    let SyncWindow {
        mut date_from,
        date_to,
        mut strategy,
        save_daily_balances,
        bank_balance_day,
        page_budget,
    } = window;
    let bank_name = account.bank().first().await?.map(|bank| bank.name);
    let country = account
        .banking_connection()
        .first()
        .await?
        .map(|connection| connection.aspsp_country);
    let known = DedupKeys::load(account).await?;
    let mut import = Import {
        account,
        bank_name,
        country,
        known,
        created: 0,
    };
    let mut pages = 0;
    let mut oldest_seen: Option<String> = None;
    let mut continuation_key;
    let mut listed = Listed::default();

    loop {
        continuation_key = Value::Null;
        let attempt: laravel::Result<()> = async {
            loop {
                let key = continuation_argument(&continuation_key)?;
                let page = provider
                    .transactions(&external_id, &date_from, date_to, key.as_deref(), strategy)
                    .await?;
                pages += 1;

                for transaction in iterated(&page.transactions)? {
                    let fingerprint = import.transaction(transaction).await?;
                    if save_daily_balances && let Some(fingerprint) = fingerprint {
                        listed.track(transaction, fingerprint, &import.account.currency_code);
                    }
                }
                oldest_seen = oldest_date(oldest_seen.take(), &page.transactions)?;
                continuation_key = page.continuation_key;

                if !(loose_casts::bool(&continuation_key) && pages < page_budget) {
                    return Ok(());
                }
            }
        }
        .await;

        match attempt {
            Ok(()) => break,
            Err(error) if matches!(error.downcast_ref(), Some(BankingError::WrongPeriod(_))) => {
                let Some(narrowed) = next_narrower_date_from(&date_from, date_to)? else {
                    return Err(error);
                };
                tracing::warn!(
                    account_id = %import.account.id,
                    rejected_date_from = %date_from,
                    retry_date_from = %narrowed,
                    date_to = %date_to,
                    "EnableBanking rejected the transactions period; retrying with a narrower window"
                );
                date_from = narrowed;
                strategy = None;
            }
            Err(error) => return Err(error),
        }
    }

    let created = import.created;
    let account = import.account;
    if save_daily_balances {
        save_balances(
            account,
            closing_balance::closing_balances(&listed.movements()?),
            bank_balance_day,
        )
        .await?;
    }
    record_pagination_frontier(account, !continuation_key.is_null(), oldest_seen, date_to, created).await?;

    tracing::info!(
        account_id = %account.id,
        new_transactions = created,
        date_from = %date_from,
        date_to = %date_to,
        pages = pages,
        "Synced transactions"
    );

    Ok(created)
}

/// The rows one sync adds to an account, and the keys that tell a transaction it already has.
struct Import<'a> {
    account: &'a mut Account,
    bank_name: Option<String>,
    country: Option<String>,
    known: DedupKeys,
    created: usize,
}

impl Import<'_> {
    /// Imports one transaction unless it is un-settled or already there, keyed by its fingerprint
    /// or, for rows stored before fingerprints existed, by the bank's id case-insensitively. The
    /// unique index on the fingerprint still stops a concurrent sync's copy. Returns the
    /// fingerprint of a settled transaction, imported or not.
    async fn transaction(&mut self, data: &Value) -> laravel::Result<Option<String>> {
        if !data.is_object() && !data.is_array() {
            return Err(malformed(
                "importTransaction(): Argument #2 ($data) must be of type array",
            ));
        }
        if is_unsettled(data) {
            return Ok(None);
        }
        let external_id = external_id(data)?;
        let fingerprint =
            transaction_fingerprint::for_transaction(data, self.bank_name.as_deref(), self.country.as_deref())?;
        if self.known.contains(&fingerprint, external_id.as_deref()) {
            return Ok(Some(fingerprint));
        }

        let currency = match &data["transaction_amount"]["currency"] {
            Value::Null => self.account.currency_code.clone(),
            currency => string(currency)?,
        };
        let amount = amount(data, &currency);
        let description = transaction_description::format(&description(data)?, self.bank_name.as_deref());
        let (creditor_name, debtor_name) = counterparties(data);
        let transaction_date = day(&booking_date(data)?)?;

        let created = create!(Transaction {
            user_id: self.account.user_id,
            space_id: self.account.space_id,
            account_id: self.account.id,
            description: description.description,
            original_description: description.original_description,
            transaction_date: transaction_date,
            amount: amount,
            currency_code: currency,
            source: TransactionSource::EnableBanking,
            external_transaction_id: external_id.clone(),
            dedup_fingerprint: Some(fingerprint.clone()),
            raw_data: Some(as_decoded_array(data)),
            creditor_name: creditor_name,
            debtor_name: debtor_name,
        })
        .await;
        let transaction = match created {
            Ok(transaction) => transaction,
            // A concurrent sync stored the same fingerprint first: a duplicate.
            Err(error) if db::is_unique_violation(&error) => return Ok(Some(fingerprint)),
            Err(error) => return Err(error),
        };
        TransactionCreated { transaction }.dispatch().await?;

        self.known.insert(fingerprint.clone(), external_id.as_deref());
        self.created += 1;

        Ok(Some(fingerprint))
    }
}

/// The dedup keys an account's transactions hold, trashed ones included.
#[derive(Default)]
struct DedupKeys {
    fingerprints: HashSet<String>,
    /// Lowercased, matching as the `utf8mb4_unicode_ci` column did before the fingerprint existed.
    external_ids: HashSet<String>,
}

/// The keys one stored transaction is known by.
#[derive(FromRow)]
struct DedupKeyRow {
    dedup_fingerprint: Option<String>,
    external_transaction_id: Option<String>,
}

impl DedupKeys {
    async fn load(account: &Account) -> laravel::Result<Self> {
        // Trashed rows included: a transaction the user deleted is not imported again.
        let rows = db::table("transactions")
            .select(["dedup_fingerprint", "external_transaction_id"])
            .filter(Transaction::account_id.eq(account.id))
            .get::<DedupKeyRow>()
            .await?;
        let mut keys = Self::default();
        for row in rows {
            keys.fingerprints.extend(row.dedup_fingerprint);
            keys.external_ids
                .extend(row.external_transaction_id.map(|id| id.to_lowercase()));
        }

        Ok(keys)
    }

    fn contains(&self, fingerprint: &str, external_id: Option<&str>) -> bool {
        self.fingerprints.contains(fingerprint)
            || external_id.is_some_and(|id| self.external_ids.contains(&id.to_lowercase()))
    }

    fn insert(&mut self, fingerprint: String, external_id: Option<&str>) {
        self.fingerprints.insert(fingerprint);
        self.external_ids.extend(external_id.map(str::to_lowercase));
    }
}

/// `$data['transaction_id'] ?? $data['entry_reference'] ?? null`, as the string column stores it.
fn external_id(data: &Value) -> laravel::Result<Option<String>> {
    let id = [&data["transaction_id"], &data["entry_reference"]]
        .into_iter()
        .find(|value| !value.is_null());

    Ok(id.map(string).transpose()?)
}

/// The amount in the currency's minor units, which are not always cents: a debit negative.
fn amount(data: &Value, currency: &str) -> i64 {
    let raw = &data["transaction_amount"]["amount"];
    let minor = money::to_minor(if raw.is_null() { 0.0 } else { loose_casts::float(raw) }, currency);

    if data["credit_debit_indicator"].as_str() == Some("DBIT") {
        -minor.abs()
    } else {
        minor.abs()
    }
}

/// The remittance lines joined, else the counterparty's name, else a placeholder.
fn description(data: &Value) -> laravel::Result<String> {
    let remittance = &data["remittance_information"];
    if loose_casts::bool(remittance) {
        let lines: Vec<&Value> = match remittance {
            Value::Array(lines) => lines.iter().collect(),
            Value::Object(lines) => lines.values().collect(),
            _ => return Err(malformed("implode(): Argument #2 ($array) must be of type ?array")),
        };
        return Ok(lines.into_iter().map(string).collect::<Result<Vec<_>, _>>()?.join(" "));
    }

    let name = [&data["creditor"]["name"], &data["debtor"]["name"]]
        .into_iter()
        .find(|value| !value.is_null());
    match name {
        Some(name) => Ok(string(name)?),
        None => Ok("Bank transaction".to_owned()),
    }
}

/// The booking date, else the transaction's, else its value date, else today: as the bank wrote it.
fn booking_date(data: &Value) -> laravel::Result<String> {
    match stated_date(data) {
        Some(date) => Ok(string(date)?),
        None => Ok(laravel::now().date().to_string()),
    }
}

/// The date the bank gave the transaction, if it gave one: the booking date before the others.
pub fn stated_date(data: &Value) -> Option<&Value> {
    [&data["booking_date"], &data["transaction_date"], &data["value_date"]]
        .into_iter()
        .find(|value| !value.is_null())
}

/// The day a date the bank wrote falls on, as Carbon parses it for the `date` cast.
pub(super) fn day(date: &str) -> laravel::Result<Date> {
    date.get(..10)
        .and_then(|day| day.parse::<Date>().ok())
        .filter(|_| date.len() == 10 || date[10..].starts_with([' ', 'T']))
        .ok_or_else(|| malformed(&format!("Could not parse '{date}': Failed to parse time string")))
}

/// The earliest booking date across a page and everything seen before it. Dates compare as text,
/// as PHP compares them.
fn oldest_date(mut oldest: Option<String>, transactions: &Value) -> laravel::Result<Option<String>> {
    for transaction in iterated(transactions)? {
        let date = booking_date(transaction)?;
        if oldest.as_ref().is_none_or(|oldest| date < *oldest) {
            oldest = Some(date);
        }
    }

    Ok(oldest)
}

/// `foreach` over a page's transactions, which PHP refuses for anything but an array.
fn iterated(transactions: &Value) -> laravel::Result<Box<dyn Iterator<Item = &Value> + Send + '_>> {
    match transactions {
        Value::Array(items) => Ok(Box::new(items.iter())),
        Value::Object(items) => Ok(Box::new(items.values())),
        other => Err(malformed(&format!(
            "foreach() argument must be of type array|object, {} given",
            value_type(other)
        ))),
    }
}

/// PHP's `get_debug_type()` of a decoded scalar.
fn value_type(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(number) if number.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "string",
        Value::Array(_) | Value::Object(_) => "array",
    }
}

/// The continuation key passed back to the bank, as PHP coerces it into a `?string`.
fn continuation_argument(key: &Value) -> laravel::Result<Option<String>> {
    match key {
        Value::Null => Ok(None),
        key => string(key)
            .map(Some)
            .map_err(|_| malformed("getTransactions(): Argument #4 ($continuationKey) must be of type ?string")),
    }
}

/// The settled transactions a run listed, each once however many times the bank lists it, for the
/// balance each day closed on.
#[derive(Default)]
struct Listed {
    /// Each one's fingerprint and balance after: transactions alike in content are told apart by
    /// the balance they leave.
    seen: HashSet<(String, Option<i64>)>,
    /// Each one's movement, or why its date can't be read.
    listed: Vec<laravel::Result<Movement>>,
}

impl Listed {
    /// Keeps a settled transaction, amounts in the account's currency.
    fn track(&mut self, transaction: &Value, fingerprint: String, currency: &str) {
        if self.seen.insert((fingerprint, balance_after(transaction, currency))) {
            self.listed.push(movement(transaction, currency));
        }
    }

    fn movements(self) -> laravel::Result<Vec<Movement>> {
        self.listed.into_iter().collect()
    }
}

/// The movement a transaction's payload makes on its account, which is held in `currency`.
///
/// # Errors
///
/// Fails when the payload's date can't be read.
pub fn movement(transaction: &Value, currency: &str) -> laravel::Result<Movement> {
    Ok(Movement {
        day: day(&booking_date(transaction)?)?,
        amount: amount(transaction, currency),
        balance_after: balance_after(transaction, currency),
    })
}

/// The balance the bank reports after a transaction, in the account's currency, which its balances
/// are in. A transaction in another currency moves the balance by an amount it doesn't give, so it
/// counts as one without a balance.
fn balance_after(transaction: &Value, currency: &str) -> Option<i64> {
    let after = &transaction["balance_after_transaction"];
    let in_currency = transaction["transaction_amount"]["currency"]
        .as_str()
        .is_none_or(|own| own == currency);

    (loose_casts::bool(after) && !after["amount"].is_null() && in_currency)
        .then(|| money::to_minor(loose_casts::float(&after["amount"]), currency))
}

/// Stores each day's closing balance as the bank's word on it (`derived` false), so the backwards
/// walk never rewrites it. The day this run stored the bank's own balance on is left as it is.
async fn save_balances(
    account: &Account,
    balances: Vec<(Date, i64)>,
    bank_balance_day: Option<Date>,
) -> laravel::Result<()> {
    for (date, balance) in balances {
        if Some(date) == bank_balance_day {
            continue;
        }
        AccountBalance::update_or_create(
            AccountBalance::account_id.eq(account.id) & AccountBalance::balance_date.eq(date),
            create!(AccountBalance {
                account_id: account.id,
                balance_date: date,
                balance: balance,
                derived: false,
                ..
            }),
        )
        .await?;
    }

    Ok(())
}

/// Remembers where a run the page budget cut short stopped, so the next one resumes there: the
/// provider pages newest first, so the next window, which starts after the newest transaction held,
/// would otherwise never reach the older history. Cleared by a run that paged to the end, and by
/// one whose backfill is spent (see [`backfill_is_spent`]).
async fn record_pagination_frontier(
    account: &mut Account,
    truncated: bool,
    oldest_seen: Option<String>,
    date_to: &str,
    created: usize,
) -> laravel::Result<()> {
    let current = account.transactions_paginate_before.map(|date| date.to_string());
    let mut frontier = next_frontier(truncated, oldest_seen.as_deref(), date_to)?;
    if let Some(next) = &frontier
        && backfill_is_spent(account, next, current.is_some(), created).await?
    {
        frontier = None;
    }

    if truncated {
        tracing::warn!(
            account_id = %account.id,
            date_to = %date_to,
            oldest_reached = oldest_seen.as_deref(),
            resume_before = frontier.as_deref(),
            dropped_marker = current.as_deref().filter(|_| frontier.is_none()),
            skipped_remainder_of = oldest_seen.as_deref().filter(|oldest| *oldest >= date_to).map(|_| date_to),
            "Transaction page budget stopped the sync early"
        );
    }

    if frontier == current {
        return Ok(());
    }
    let frontier = frontier.as_deref().map(day).transpose()?;
    update!(account {
        transactions_paginate_before: frontier
    })
    .await?;

    Ok(())
}

/// Whether walking further back has stopped paying: the history behind the frontier is already
/// synced, or a run that resumed a marker imported nothing at all.
async fn backfill_is_spent(account: &Account, frontier: &str, resumed: bool, created: usize) -> laravel::Result<bool> {
    if resumed && created == 0 {
        return Ok(true);
    }

    account.has_synced_transactions_before(day(frontier)?).await
}

/// Where the next run picks the history up, or `None` when nothing is owed. Always earlier than
/// `date_to`, so the walk ends.
fn next_frontier(truncated: bool, oldest_seen: Option<&str>, date_to: &str) -> laravel::Result<Option<String>> {
    let Some(oldest_seen) = oldest_seen.filter(|_| truncated) else {
        return Ok(None);
    };
    if oldest_seen < date_to {
        return Ok(Some(oldest_seen.to_owned()));
    }

    // The budget ran out without getting past that date: step over the day rather than re-read it.
    Ok(Some(day(date_to)?.yesterday()?.to_string()))
}

/// The next window start strictly later than `date_from` down the lookback ladder, or `None` once
/// no step narrows it.
fn next_narrower_date_from(date_from: &str, date_to: &str) -> laravel::Result<Option<String>> {
    let to = day(date_to)?;

    for days in WRONG_PERIOD_LOOKBACK_DAYS {
        let candidate = to.checked_sub(laravel::time::ToSpan::days(days))?.to_string();
        if candidate.as_str() > date_from {
            return Ok(Some(candidate));
        }
    }

    Ok(None)
}

/// A payload PHP can't read into what it expects: its type error or warning, turned into an error.
pub(super) fn malformed(message: &str) -> laravel::Error {
    laravel::Error::msg(message.to_owned())
}

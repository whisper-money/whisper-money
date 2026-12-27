//! The round of online syncs a user's visit starts, kept in the cache while its cooldown lasts so
//! that the app can show how it is going.
//!
//! The round is the cooldown: claiming its key both starts it and publishes it, so whoever reads the
//! key never finds a round claimed but not yet announced. From then on nobody rewrites what someone
//! else wrote: the claimant fills in the round before it queues anything, and each bank's result has a
//! key of its own, however many workers finish at once.

use std::cmp::Reverse;
use std::collections::BTreeMap;

use laravel::cache;
use laravel::db::{self, FromRow, col};
use laravel::str::Uuid;
use laravel::time::civil::Date;
use laravel::time::{Timestamp, ToSpan};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::psu_headers::PsuHeaders;
use crate::config::accounts::Accounts;
use crate::config::services::Services;
use crate::enums::{BankingProvider, TransactionSource};
use crate::jobs::banking::SyncBankingConnectionJob;
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, BankingConnection, Transaction, User};

/// At most one round per user in this window, however many tabs they open.
const COOLDOWN_MINUTES: i64 = 30;

/// A connection synced more recently than this has nothing new enough to ask the bank for.
const RECENTLY_SYNCED_MINUTES: i64 = 15;

/// How long a round waits for its banks, the time a sync's attempt has. One that says nothing by then
/// (a worker that died, a queue that is behind) counts as no answer; should it answer later, the round
/// stays finished and shows what it brought.
const DEADLINE_SECONDS: i64 = 120;

/// How many of its newest transactions a round shows.
const NEWEST_SHOWN: usize = 4;

/// A user's round, as its cache key holds it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Round {
    id: Uuid,
    /// In whole seconds, as the `created_at` of the transactions it brings.
    started_at: Timestamp,
    /// The banks it asks, or `None` until they are known.
    banks: Option<Vec<AskedBank>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct AskedBank {
    connection_id: Uuid,
    /// Each account's balance before the round.
    balances: Balances,
}

type Balances = BTreeMap<Uuid, Balance>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Balance {
    amount: i64,
    currency: String,
}

/// How a bank stands in a round.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BankState {
    Waiting,
    Done,
    /// It wasn't asked or didn't serve us; a scheduled sync will try again.
    NoAnswer,
    /// It won't sync again until the user reconnects it.
    NeedsUser,
}

/// What a sync got out of its bank.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Another sync of the connection had its place, and what that one brings isn't the round's.
    NotAsked,
    Nothing,
    /// The transactions, and the balances of these accounts.
    Served(Vec<Uuid>),
}

/// What a bank's sync left, in a cache key of its own.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct BankResult {
    state: BankState,
    finished_at: Timestamp,
    /// Each account's balance after the sync, but for those the bank didn't give.
    balances: Balances,
    new_transactions: usize,
    newest: Vec<Uuid>,
    /// The accounts the new transactions are in, and their first and last day.
    accounts: Vec<Uuid>,
    days: Option<(Date, Date)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum RoundState {
    None,
    Starting,
    Running,
    Finished,
}

/// The round as the app reads it.
#[derive(Debug, Serialize)]
pub struct Status {
    state: RoundState,
    id: Option<Uuid>,
    started_at: Option<Timestamp>,
    finished_at: Option<Timestamp>,
    banks: Vec<BankStatus>,
    transactions: NewTransactions,
}

#[derive(Debug, Serialize)]
struct BankStatus {
    id: Uuid,
    name: String,
    logo: Option<String>,
    state: BankState,
    new_transactions: usize,
    accounts: Vec<AccountStatus>,
}

#[derive(Debug, Serialize)]
struct AccountStatus {
    id: Uuid,
    name: String,
    currency: String,
    balance_before: Option<i64>,
    balance_after: Option<i64>,
}

#[derive(Debug, Default, Serialize)]
struct NewTransactions {
    count: usize,
    newest: Vec<NewTransaction>,
    /// The transactions list on the accounts and days the new ones are in.
    url: Option<String>,
}

#[derive(Debug, Serialize, FromRow)]
struct NewTransaction {
    id: Uuid,
    account_id: Uuid,
    description: String,
    amount: i64,
    #[serde(rename = "currency")]
    currency_code: String,
    #[serde(rename = "date")]
    transaction_date: Date,
}

/// Claims a round for the user, unless they had one within the cooldown or can't have any. The
/// caller goes on to [`Round::queue`] it.
///
/// # Errors
///
/// Fails when the config or the cache can't be read or written.
pub async fn claim(user: &User) -> laravel::Result<Option<Round>> {
    if !Services::current().await?.open_banking_enabled
        || user.is_restricted_shared_account(&Accounts::current().await?)
    {
        return Ok(None);
    }
    let round = Round {
        id: laravel::str::uuid(),
        started_at: Timestamp::from_second(laravel::now().timestamp().as_second())?,
        banks: None,
    };

    let claimed = cache::add(&round_key(user.id), &round, COOLDOWN_MINUTES.minutes()).await?;

    Ok(claimed.then_some(round))
}

impl Round {
    /// Queues the online sync of every connection of the user worth one, with the headers they sent.
    ///
    /// # Errors
    ///
    /// Fails when the user's connections can't be read.
    pub async fn queue(mut self, user: &User, psu_headers: &PsuHeaders) -> laravel::Result<()> {
        let connections = match due_connections(user).await {
            Ok(connections) => connections,
            Err(error) => {
                self.announce(user.id, Vec::new()).await;
                return Err(error);
            }
        };
        let mut banks = Vec::with_capacity(connections.len());
        for connection in &connections {
            let balances = balances_of(connection).await.unwrap_or_else(|error| {
                tracing::warn!(%error, connection_id = %connection.id, "The balances before an app-open sync were not read");
                Balances::new()
            });
            banks.push(AskedBank {
                connection_id: connection.id,
                balances,
            });
        }
        self.announce(user.id, banks).await;

        for connection in &connections {
            let queued = SyncBankingConnectionJob::queue_online(connection, psu_headers.clone())
                .await
                .unwrap_or_else(|error| {
                    tracing::warn!(%error, connection_id = %connection.id, "An app-open sync was not queued");
                    false
                });
            if !queued {
                record(connection, &Answer::NotAsked).await;
            }
        }

        Ok(())
    }

    /// Tells which banks the round asks. The syncs go on without it: the round then ends unseen.
    async fn announce(&mut self, user_id: Uuid, banks: Vec<AskedBank>) {
        self.banks = Some(banks);
        if let Err(error) = cache::put(&round_key(user_id), &*self, COOLDOWN_MINUTES.minutes()).await {
            tracing::warn!(%error, "An app-open sync round was not recorded");
        }
    }

    async fn of(user_id: Uuid) -> laravel::Result<Option<Self>> {
        // The key held a bare `true` before the rounds were recorded.
        let stored: Option<Value> = cache::get(&round_key(user_id)).await?;

        Ok(stored.and_then(|round| serde_json::from_value(round).ok()))
    }

    fn deadline(&self) -> Timestamp {
        self.started_at + DEADLINE_SECONDS.seconds()
    }

    /// What is left of the cooldown. The results go no further, so the next round finds none.
    fn seconds_left(&self) -> i64 {
        let ends = self.started_at + COOLDOWN_MINUTES.minutes();

        (ends.as_second() - laravel::now().timestamp().as_second()).max(1)
    }
}

fn round_key(user_id: Uuid) -> String {
    format!("banking:app-open-sync:{user_id}")
}

/// One key per connection, not per round: the cache table keeps its expired rows until their key is
/// written again.
fn result_key(connection_id: Uuid) -> String {
    format!("banking:app-open-sync:result:{connection_id}")
}

async fn due_connections(user: &User) -> laravel::Result<Vec<BankingConnection>> {
    let recently = laravel::now().timestamp() - RECENTLY_SYNCED_MINUTES.minutes();
    let connections = BankingConnection::query()
        .filter(
            BankingConnection::user_id.eq(user.id)
                & BankingConnection::not_deleted()
                & BankingConnection::provider.eq(BankingProvider::EnableBanking)
                & BankingConnection::syncable_state()
                & BankingConnection::not_synced_since(recently),
        )
        .get()
        .await?;
    let mut due = Vec::with_capacity(connections.len());
    for connection in connections {
        if !connection.is_off_owners_plan(user).await? {
            due.push(connection);
        }
    }

    Ok(due)
}

/// Ends `connection`'s part in its owner's round, if it has one. It never fails: a sync is worth more
/// than the news of it.
pub async fn record(connection: &BankingConnection, answer: &Answer) {
    if let Err(error) = try_record(connection, answer).await {
        tracing::warn!(%error, connection_id = %connection.id, "The result of an app-open sync was not recorded");
    }
}

async fn try_record(connection: &BankingConnection, answer: &Answer) -> laravel::Result<()> {
    let Some(round) = Round::of(connection.user_id).await? else {
        return Ok(());
    };
    let mut asked = round.banks.iter().flatten();
    if !asked.any(|bank| bank.connection_id == connection.id) {
        return Ok(());
    }

    let result = BankResult::of(connection, answer, round.started_at)
        .await
        .unwrap_or_else(|error| {
            tracing::warn!(%error, connection_id = %connection.id, "What an app-open sync brought was not read");
            BankResult::empty(BankState::NoAnswer)
        });
    let (key, ttl) = (result_key(connection.id), round.seconds_left().seconds());
    if result.state == BankState::NoAnswer {
        // The job's `failed` hook also comes here, after the run it follows said what happened.
        cache::add(&key, &result, ttl).await?;
    } else {
        cache::put(&key, &result, ttl).await?;
    }

    Ok(())
}

impl BankResult {
    fn empty(state: BankState) -> Self {
        Self {
            state,
            finished_at: laravel::now().timestamp(),
            balances: Balances::new(),
            new_transactions: 0,
            newest: Vec::new(),
            accounts: Vec::new(),
            days: None,
        }
    }

    async fn of(connection: &BankingConnection, answer: &Answer, started_at: Timestamp) -> laravel::Result<Self> {
        let state = if matches!(answer, Answer::Served(_)) {
            BankState::Done
        } else if connection.requires_user_action() {
            BankState::NeedsUser
        } else {
            BankState::NoAnswer
        };
        let mut result = Self::empty(state);
        if *answer == Answer::NotAsked {
            return Ok(result);
        }
        if let Answer::Served(balances_given) = answer {
            result.balances = balances_of(connection).await?;
            result
                .balances
                .retain(|account_id, _| balances_given.contains(account_id));
        }

        let new = new_transactions(connection, started_at).await?;
        let days = new.iter().map(|row| row.transaction_date);
        result.new_transactions = new.len();
        result.newest = new.iter().take(NEWEST_SHOWN).map(|row| row.id).collect();
        result.accounts = new.iter().map(|row| row.account_id).collect();
        result.accounts.sort_unstable();
        result.accounts.dedup();
        result.days = days.clone().min().zip(days.max());

        Ok(result)
    }
}

#[derive(FromRow)]
struct BalanceRow {
    account_id: Uuid,
    amount: i64,
    currency: String,
}

/// The latest balance of each of the connection's accounts that has one. The bank dates it in its own
/// day, which may be tomorrow in UTC or behind the user's: up to the latest day it is anywhere.
async fn balances_of(connection: &BankingConnection) -> laravel::Result<Balances> {
    let (connection_id, user_id) = (connection.id, connection.user_id);
    let today = (laravel::now() + 14.hours()).date();
    let rows: Vec<BalanceRow> = db::query!(
        "SELECT accounts.id AS account_id, latest.balance AS amount, accounts.currency_code AS currency
         FROM accounts JOIN account_balances AS latest ON latest.account_id = accounts.id
         WHERE accounts.banking_connection_id = {connection_id} AND accounts.user_id = {user_id}
           AND accounts.deleted_at IS NULL
           AND latest.balance_date = (SELECT MAX(balance_date) FROM account_balances
                                      WHERE account_id = accounts.id AND balance_date <= {today})"
    )
    .select_as::<BalanceRow>()
    .await?;

    Ok(rows
        .into_iter()
        .map(
            |BalanceRow {
                 account_id,
                 amount,
                 currency,
             }| (account_id, Balance { amount, currency }),
        )
        .collect())
}

#[derive(FromRow)]
struct NewRow {
    id: Uuid,
    account_id: Uuid,
    transaction_date: Date,
}

/// What the bank sent since the round started, newest first. Only the round's own sync can have
/// brought it: a connection syncs once at a time, and wasn't synced in the minutes before.
async fn new_transactions(connection: &BankingConnection, since: Timestamp) -> laravel::Result<Vec<NewRow>> {
    let accounts = db::table("accounts")
        .select(["id"])
        .filter(Account::banking_connection_id.eq(connection.id) & Account::not_deleted());

    db::table("transactions")
        .select(["id", "account_id", "transaction_date"])
        .filter(
            Transaction::user_id.eq(connection.user_id)
                & Transaction::source.eq(TransactionSource::EnableBanking)
                & Transaction::created_at.ge(since)
                & Transaction::account_id.is_in(accounts)
                & Transaction::not_deleted(),
        )
        .order_by(col("transaction_date").desc())
        .order_by(col("id").desc())
        .get::<NewRow>()
        .await
}

/// The columns of a connection the app shows: loading the model would decrypt its credentials.
#[derive(FromRow)]
struct ConnectionRow {
    id: Uuid,
    aspsp_name: String,
    aspsp_logo: Option<String>,
}

#[derive(FromRow)]
struct AccountRow {
    id: Uuid,
    name: String,
    currency_code: String,
    banking_connection_id: Uuid,
}

impl Status {
    /// The user's round.
    ///
    /// # Errors
    ///
    /// Fails when the cache or the user's rows can't be read.
    pub async fn of(user: &User) -> laravel::Result<Self> {
        let Some(round) = Round::of(user.id).await? else {
            return Ok(Self::none());
        };
        let is_overdue = laravel::now().timestamp() >= round.deadline();
        let Some(asked) = &round.banks else {
            return Ok(if is_overdue {
                Self::none()
            } else {
                Self {
                    state: RoundState::Starting,
                    id: Some(round.id),
                    started_at: Some(round.started_at),
                    ..Self::none()
                }
            });
        };
        if asked.is_empty() {
            return Ok(Self::none());
        }

        let results: Vec<Option<BankResult>> =
            cache::many(asked.iter().map(|bank| result_key(bank.connection_id))).await?;
        let (connections, accounts) = rows_of(user, asked).await?;
        // By name, and without those the user deleted meanwhile.
        let banks: Vec<(&ConnectionRow, &AskedBank, Option<&BankResult>)> = connections
            .iter()
            .filter_map(|connection| {
                let (bank, result) = asked
                    .iter()
                    .zip(&results)
                    .find(|(bank, _)| bank.connection_id == connection.id)?;
                Some((connection, bank, result.as_ref()))
            })
            .collect();
        if banks.is_empty() {
            return Ok(Self::none());
        }

        let answered: Option<Vec<Timestamp>> = banks
            .iter()
            .map(|(_, _, result)| result.map(|result| result.finished_at))
            .collect();
        let finished_at = match answered {
            Some(finished) => finished.into_iter().max(),
            None => is_overdue.then(|| round.deadline()),
        };

        Ok(Self {
            state: if finished_at.is_some() {
                RoundState::Finished
            } else {
                RoundState::Running
            },
            id: Some(round.id),
            started_at: Some(round.started_at),
            finished_at,
            banks: banks
                .iter()
                .map(|(connection, asked, result)| BankStatus::of(connection, asked, *result, &accounts, is_overdue))
                .collect(),
            transactions: NewTransactions::of(user, banks.iter().filter_map(|(_, _, result)| *result)).await?,
        })
    }

    fn none() -> Self {
        Self {
            state: RoundState::None,
            id: None,
            started_at: None,
            finished_at: None,
            banks: Vec::new(),
            transactions: NewTransactions::default(),
        }
    }
}

/// The asked connections the user still has, by name, and their accounts.
async fn rows_of(user: &User, asked: &[AskedBank]) -> laravel::Result<(Vec<ConnectionRow>, Vec<AccountRow>)> {
    let ids: Vec<Uuid> = asked.iter().map(|bank| bank.connection_id).collect();
    let connections = db::table("banking_connections")
        .select(["id", "aspsp_name", "aspsp_logo"])
        .filter(
            BankingConnection::id.is_in(ids.clone())
                & BankingConnection::user_id.eq(user.id)
                & BankingConnection::not_deleted(),
        )
        .order_by("aspsp_name")
        .order_by("id")
        .get::<ConnectionRow>()
        .await?;
    let accounts = db::table("accounts")
        .select(["id", "name", "currency_code", "banking_connection_id"])
        .filter(
            Account::banking_connection_id.is_in(ids.into_iter().map(Some))
                & Account::user_id.eq(user.id)
                & Account::not_deleted(),
        )
        .order_by("position")
        .order_by("id")
        .get::<AccountRow>()
        .await?;

    Ok((connections, accounts))
}

impl BankStatus {
    fn of(
        connection: &ConnectionRow,
        asked: &AskedBank,
        result: Option<&BankResult>,
        accounts: &[AccountRow],
        is_overdue: bool,
    ) -> Self {
        let state = match result {
            Some(result) => result.state,
            None if is_overdue => BankState::NoAnswer,
            None => BankState::Waiting,
        };
        // An amount only stands beside others of the currency the account has now.
        let in_currency = |balances: &Balances, account: &AccountRow| {
            balances
                .get(&account.id)
                .filter(|balance| balance.currency == account.currency_code)
                .map(|balance| balance.amount)
        };
        let accounts = accounts
            .iter()
            .filter(|account| account.banking_connection_id == connection.id)
            .map(|account| {
                let done = result.filter(|result| result.state == BankState::Done);
                AccountStatus {
                    id: account.id,
                    name: account.name.clone(),
                    currency: account.currency_code.clone(),
                    balance_before: done.and_then(|_| in_currency(&asked.balances, account)),
                    balance_after: done.and_then(|result| in_currency(&result.balances, account)),
                }
            })
            .collect();

        Self {
            id: connection.id,
            name: connection.aspsp_name.clone(),
            logo: connection.aspsp_logo.clone(),
            state,
            new_transactions: result.map_or(0, |result| result.new_transactions),
            accounts,
        }
    }
}

impl NewTransactions {
    async fn of<'a>(user: &User, results: impl Iterator<Item = &'a BankResult>) -> laravel::Result<Self> {
        let results: Vec<&BankResult> = results.filter(|result| result.new_transactions > 0).collect();
        if results.is_empty() {
            return Ok(Self::default());
        }

        let ids: Vec<Uuid> = results.iter().flat_map(|result| result.newest.clone()).collect();
        let mut newest = db::table("transactions")
            .select([
                "id",
                "account_id",
                "description",
                "amount",
                "currency_code",
                "transaction_date",
            ])
            .filter(Transaction::id.is_in(ids) & Transaction::user_id.eq(user.id) & Transaction::not_deleted())
            .get::<NewTransaction>()
            .await?;
        newest.sort_by_key(|row| Reverse((row.transaction_date, row.id)));
        newest.truncate(NEWEST_SHOWN);

        let accounts: Vec<String> = results
            .iter()
            .flat_map(|result| &result.accounts)
            .map(ToString::to_string)
            .collect();
        let from = results.iter().filter_map(|result| result.days).map(|days| days.0).min();
        let to = results.iter().filter_map(|result| result.days).map(|days| days.1).max();

        Ok(Self {
            count: results.iter().map(|result| result.new_transactions).sum(),
            newest,
            url: from.zip(to).map(|(from, to)| {
                format!(
                    "/transactions?account_ids={}&date_from={from}&date_to={to}",
                    accounts.join(",")
                )
            }),
        })
    }
}

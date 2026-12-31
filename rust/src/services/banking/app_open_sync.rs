//! The round of syncs a user's visit starts, one per connection worth asking, kept in the cache while
//! its cooldown lasts so that the app can show how it is going.
//!
//! The round is the cooldown: claiming its key both starts it and publishes it with its banks, so
//! nobody finds one claimed but not yet announced. From then on nobody rewrites it: each bank's result
//! has a key of its own, however many workers finish at once.
//!
//! What a scheduled sync brought is kept too, for the connections a round doesn't ask because that sync
//! was just before it.

use std::cmp::Reverse;
use std::collections::BTreeMap;

use laravel::cache;
use laravel::db::{self, Condition, FromRow, col};
use laravel::str::Uuid;
use laravel::time::civil::Date;
use laravel::time::{Timestamp, ToSpan};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::psu_headers::PsuHeaders;
use crate::config::accounts::Accounts;
use crate::config::services::Services;
use crate::enums::{BankingConnectionUserAction, BankingProvider};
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

/// How long what a scheduled sync brought is news.
const SCHEDULED_HOURS: i64 = 24;

/// A user's round, as its cache key holds it.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Round {
    id: Uuid,
    /// In whole seconds, as the `created_at` of the transactions it brings.
    started_at: Timestamp,
    banks: Vec<AskedBank>,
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

/// A connection as a scheduled sync found it, kept for its retry: a first attempt may have written part
/// of what the bank gave.
#[derive(Debug, Serialize, Deserialize)]
struct ScheduledStart {
    started_at: Timestamp,
    balances: Balances,
}

/// What a connection's latest scheduled sync changed.
#[derive(Debug, Serialize, Deserialize)]
struct ScheduledSync {
    /// The `last_synced_at` it left: another one means that a later sync came after.
    synced_at: Timestamp,
    /// Each account's balance before the sync.
    balances: Balances,
    result: BankResult,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum RoundState {
    None,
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
    /// The user's other working connections, which the round didn't ask, or all when there is none.
    /// Apart from `banks`: a page from before they were sent counts every one of those as asked.
    others: Vec<OtherBank>,
    /// When the latest result there is to see ended: the round, or a scheduled sync of `others` that
    /// brought transactions. The app sends it back as `seen_until` once the user has seen it.
    result_at: Option<Timestamp>,
    /// Those of `banks` and `others` the user hasn't seen, or all once they have seen everything. Only
    /// those of `banks` while the round runs.
    transactions: NewTransactions,
}

#[derive(Debug, Serialize)]
struct BankStatus {
    id: Uuid,
    name: String,
    logo: Option<String>,
    state: BankState,
    /// Whether it has transactions to bring, and not only balances.
    brings_transactions: bool,
    /// How the user brings it back when it needs them.
    user_action: BankingConnectionUserAction,
    new_transactions: usize,
    accounts: Vec<AccountStatus>,
}

/// A connection the round didn't ask, as its last sync left it.
#[derive(Debug, Serialize)]
struct OtherBank {
    id: Uuid,
    name: String,
    logo: Option<String>,
    updated_at: Option<Timestamp>,
    /// Those its last sync brought, when it was a scheduled one: none if the user has seen them and there
    /// is something newer, as in `transactions`.
    new_transactions: usize,
    accounts: Vec<AccountStatus>,
}

#[derive(Debug, Serialize)]
struct AccountStatus {
    id: Uuid,
    name: String,
    currency: String,
    /// Unknown for a connection the round didn't ask, unless its last sync was a scheduled one.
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

/// Starts a round for the user and returns the connections it asks, for the caller to [`queue`]: none
/// when they had a round within the cooldown, or have no bank worth asking.
///
/// # Errors
///
/// Fails when the config, the cache or the user's connections can't be read.
pub async fn claim(user: &User) -> laravel::Result<Vec<BankingConnection>> {
    if user.is_restricted_shared_account(&Accounts::current().await?) || cache::has(&round_key(user.id)).await? {
        return Ok(Vec::new());
    }
    let connections = due_connections(user).await?;
    if connections.is_empty() {
        return Ok(connections);
    }

    let mut banks = Vec::with_capacity(connections.len());
    for connection in &connections {
        let balances = balances_of(user.id, &[connection.id]).await.unwrap_or_else(|error| {
            tracing::warn!(%error, connection_id = %connection.id, "The balances before an app-open sync were not read");
            Balances::new()
        });
        banks.push(AskedBank {
            connection_id: connection.id,
            balances,
        });
    }
    let round = Round {
        id: laravel::str::uuid(),
        started_at: this_second(),
        banks,
    };
    // Another tab may have got here first.
    let claimed = cache::add(&round_key(user.id), &round, COOLDOWN_MINUTES.minutes()).await?;

    Ok(if claimed { connections } else { Vec::new() })
}

/// Queues the sync of each connection of a claimed round, with the headers its user sent.
pub async fn queue(connections: &[BankingConnection], psu_headers: &PsuHeaders) {
    for connection in connections {
        let queued = SyncBankingConnectionJob::queue_app_opened(connection, psu_headers)
            .await
            .unwrap_or_else(|error| {
                tracing::warn!(%error, connection_id = %connection.id, "An app-open sync was not queued");
                false
            });
        if !queued {
            record(connection, &Answer::NotAsked).await;
        }
    }
}

fn this_second() -> Timestamp {
    whole_seconds(laravel::now().timestamp())
}

fn whole_seconds(time: Timestamp) -> Timestamp {
    Timestamp::from_second(time.as_second()).expect("a time without its fraction is one")
}

impl Round {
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

fn scheduled_start_key(connection_id: Uuid) -> String {
    format!("banking:scheduled-sync:start:{connection_id}")
}

fn scheduled_key(connection_id: Uuid) -> String {
    format!("banking:scheduled-sync:result:{connection_id}")
}

/// The user's connections meeting `condition` that still sync, by name.
async fn active_connections(user: &User, condition: Condition) -> laravel::Result<Vec<ConnectionRow>> {
    let connections = connection_rows(user, BankingConnection::syncable_state() & condition).await?;
    // The API-key providers work without Enable Banking's credentials.
    let has_enable_banking = Services::current().await?.open_banking_enabled;
    let mut active = Vec::with_capacity(connections.len());
    // Once per provider: a page asks every two seconds while its round runs.
    let mut on_plan: Vec<(BankingProvider, bool)> = Vec::new();
    for connection in connections {
        let provider = connection.provider;
        if !provider.uses_api_key() && !has_enable_banking {
            continue;
        }
        let known = on_plan.iter().find(|(known, _)| *known == provider);
        let is_on_plan = if let Some((_, is_on_plan)) = known {
            *is_on_plan
        } else {
            let is_on_plan = !BankingConnection::is_provider_off_plan(provider, user).await?;
            on_plan.push((provider, is_on_plan));
            is_on_plan
        };
        if is_on_plan {
            active.push(connection);
        }
    }

    Ok(active)
}

async fn due_connections(user: &User) -> laravel::Result<Vec<BankingConnection>> {
    let recently = laravel::now().timestamp() - RECENTLY_SYNCED_MINUTES.minutes();
    let active = active_connections(user, BankingConnection::not_synced_since(recently)).await?;
    if active.is_empty() {
        return Ok(Vec::new());
    }

    let mut due = BankingConnection::query()
        .filter(BankingConnection::id.is_in(active.into_iter().map(|connection| connection.id)))
        .get()
        .await?;
    due.retain(|connection| connection.provider.meters_background_access() || !connection.is_rate_limited());
    // The banks first, as they were alone: no broker's sync holds them up.
    due.sort_by_key(|connection| connection.provider.uses_api_key());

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
    if !round.banks.iter().any(|bank| bank.connection_id == connection.id) {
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

/// Notes how a scheduled sync of `connection` that starts at `started_at` finds it, on its first attempt.
/// It never fails, as [`record`].
pub async fn start_scheduled(connection: &BankingConnection, started_at: Timestamp) {
    let noted = async {
        let start = ScheduledStart {
            started_at: whole_seconds(started_at),
            balances: balances_of(connection.user_id, &[connection.id]).await?,
        };

        cache::put(&scheduled_start_key(connection.id), &start, 30.minutes()).await
    };
    if let Err(error) = noted.await {
        tracing::warn!(%error, connection_id = %connection.id, "The start of a scheduled sync was not noted");
    }
}

/// Keeps what a scheduled sync of `connection` changed, if its bank answered. It never fails, as
/// [`record`].
pub async fn record_scheduled(connection: &BankingConnection, answer: &Answer) {
    if let Err(error) = try_record_scheduled(connection, answer).await {
        tracing::warn!(%error, connection_id = %connection.id, "The result of a scheduled sync was not recorded");
    }
}

async fn try_record_scheduled(connection: &BankingConnection, answer: &Answer) -> laravel::Result<()> {
    // Without a start, a worker from before this was recorded made the first attempt.
    let Some(start) = cache::pull::<ScheduledStart>(&scheduled_start_key(connection.id)).await? else {
        return Ok(());
    };
    // A superseded run leaves the connection as it was: nothing of it is the latest sync.
    let Some(synced_at) = connection.last_synced_at.filter(|at| *at >= start.started_at) else {
        return Ok(());
    };
    if !matches!(answer, Answer::Served(_)) {
        return Ok(());
    }

    let scheduled = ScheduledSync {
        synced_at,
        balances: start.balances,
        result: BankResult::of(connection, answer, start.started_at).await?,
    };

    cache::put(&scheduled_key(connection.id), &scheduled, SCHEDULED_HOURS.hours()).await
}

impl ScheduledSync {
    /// Of these connections, what those whose last sync was a scheduled one got from it.
    async fn latest_of(connections: &[ConnectionRow]) -> laravel::Result<BTreeMap<Uuid, Self>> {
        if connections.is_empty() {
            return Ok(BTreeMap::new());
        }
        // One that can't be read, from another version, is only one less to show.
        let stored: Vec<Option<Value>> =
            cache::many(connections.iter().map(|connection| scheduled_key(connection.id))).await?;

        Ok(connections
            .iter()
            .zip(stored)
            .filter_map(|(connection, scheduled)| {
                let scheduled: Self = serde_json::from_value(scheduled?).ok()?;
                // The column rounds to whole seconds.
                let gap = connection.last_synced_at?.as_second() - scheduled.synced_at.as_second();

                (gap.abs() <= 1).then_some((connection.id, scheduled))
            })
            .collect())
    }

    /// The balances before it that `current` can be compared with: of the accounts still at the balance
    /// it left them, and not one the user has changed since.
    fn balances_before(&self, current: &Balances) -> Balances {
        self.balances
            .iter()
            .filter(|(id, _)| {
                let left = self.result.balances.get(id);
                left.is_some() && left == current.get(id)
            })
            .map(|(id, balance)| (*id, balance.clone()))
            .collect()
    }
}

impl BankResult {
    fn empty(state: BankState) -> Self {
        Self {
            state,
            finished_at: this_second(),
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
            result.balances = balances_of(connection.user_id, &[connection.id]).await?;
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

/// The latest balance of each of these connections' accounts that has one. The bank dates it in its own
/// day, which may be tomorrow in UTC or behind the user's: up to the latest day it is anywhere.
async fn balances_of(user_id: Uuid, connection_ids: &[Uuid]) -> laravel::Result<Balances> {
    let today = (laravel::now() + 14.hours()).date();
    let rows: Vec<BalanceRow> = db::query!(
        "SELECT accounts.id AS account_id, latest.balance AS amount, accounts.currency_code AS currency
         FROM accounts JOIN account_balances AS latest ON latest.account_id = accounts.id
         WHERE accounts.banking_connection_id IN ({...connection_ids}) AND accounts.user_id = {user_id}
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

/// What the bank sent since the sync started, newest first. Only that sync can have brought it: a
/// connection syncs once at a time, and wasn't synced in the minutes before.
async fn new_transactions(connection: &BankingConnection, since: Timestamp) -> laravel::Result<Vec<NewRow>> {
    let Some(source) = connection.provider.transaction_source() else {
        return Ok(Vec::new());
    };
    let accounts = db::table("accounts")
        .select(["id"])
        .filter(Account::banking_connection_id.eq(connection.id) & Account::not_deleted());

    db::table("transactions")
        .select(["id", "account_id", "transaction_date"])
        .filter(
            Transaction::user_id.eq(connection.user_id)
                & Transaction::source.eq(source)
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
    provider: BankingProvider,
    aspsp_name: String,
    aspsp_logo: Option<String>,
    last_synced_at: Option<Timestamp>,
}

#[derive(FromRow)]
struct AccountRow {
    id: Uuid,
    name: String,
    currency_code: String,
    banking_connection_id: Uuid,
}

impl Status {
    /// The user's round, and their connections it didn't ask. `seen_until` is the `result_at` of the
    /// latest answer the user has seen the result of.
    ///
    /// # Errors
    ///
    /// Fails when the config, the cache or the user's rows can't be read.
    pub async fn of(user: &User, seen_until: Option<Timestamp>) -> laravel::Result<Self> {
        let (mut status, mut results) = match Round::of(user.id).await? {
            Some(round) => Self::of_round(user, &round).await?,
            None => (Self::none(), BTreeMap::new()),
        };
        if !user.is_restricted_shared_account(&Accounts::current().await?) {
            let (others, scheduled) = OtherBank::all_but(&status.banks, user).await?;
            status.others = others;
            results.extend(scheduled);
        }

        if status.state != RoundState::Running {
            let news = results.values().filter(|result| result.new_transactions > 0);
            status.result_at = news.map(|result| result.finished_at).chain(status.result_at).max();
        }
        let is_seen = |at: Timestamp| seen_until.is_some_and(|seen_until| at <= seen_until);
        if !status.result_at.is_some_and(is_seen) {
            results.retain(|_, result| !is_seen(result.finished_at));
            // Each bank's count is of the same ones as the total.
            let count = |id: &Uuid| results.get(id).map_or(0, |result| result.new_transactions);
            for bank in &mut status.banks {
                bank.new_transactions = count(&bank.id);
            }
            for bank in &mut status.others {
                bank.new_transactions = count(&bank.id);
            }
        }
        if status.state == RoundState::Running {
            // Beside the banks being asked, those of another would look like theirs.
            results.retain(|id, _| status.banks.iter().any(|bank| bank.id == *id));
        }
        status.transactions = NewTransactions::of(user, results.values()).await?;

        Ok(status)
    }

    /// The round, but for its transactions, and the results of its banks.
    async fn of_round(user: &User, round: &Round) -> laravel::Result<(Self, BTreeMap<Uuid, BankResult>)> {
        let is_overdue = laravel::now().timestamp() >= round.deadline();
        let asked = &round.banks;
        let results: Vec<Option<BankResult>> =
            cache::many(asked.iter().map(|bank| result_key(bank.connection_id))).await?;
        let ids: Vec<Uuid> = asked.iter().map(|bank| bank.connection_id).collect();
        let connections = connection_rows(user, BankingConnection::id.is_in(ids.clone())).await?;
        let accounts = account_rows(user, ids).await?;
        // By name, and without those the user deleted meanwhile.
        let mut banks: Vec<(&ConnectionRow, Balances, Option<BankResult>)> = connections
            .iter()
            .filter_map(|connection| {
                let (bank, result) = asked
                    .iter()
                    .zip(&results)
                    .find(|(bank, _)| bank.connection_id == connection.id)?;
                Some((connection, bank.balances.clone(), result.clone()))
            })
            .collect();
        if banks.is_empty() {
            return Ok((Self::none(), BTreeMap::new()));
        }

        let answered: Option<Vec<Timestamp>> = banks
            .iter()
            .map(|(_, _, result)| result.as_ref().map(|result| result.finished_at))
            .collect();
        let mut finished_at = match answered {
            Some(finished) => finished.into_iter().max(),
            None => is_overdue.then(|| round.deadline()),
        };
        // One without news, after it, is nothing more to see.
        let result_at = finished_at;
        // The round outlives its result: a scheduled sync may have come after it.
        if finished_at.is_some() {
            let mut scheduled = ScheduledSync::latest_of(&connections).await?;
            for (connection, balances, result) in &mut banks {
                let Some(latest) = scheduled.remove(&connection.id) else {
                    continue;
                };
                let since = result.as_ref().map_or(round.started_at, |result| result.finished_at);
                let state = result.as_ref().map_or(BankState::NoAnswer, |result| result.state);
                if latest.result.finished_at >= since {
                    finished_at = finished_at.max(Some(latest.result.finished_at));
                    *balances = latest.balances;
                    *result = Some(latest.result);
                } else if state != BankState::Done && result.as_ref().is_none_or(|result| result.new_transactions == 0)
                {
                    // It gave the round nothing: what that sync brought is still its latest news.
                    *result = Some(BankResult { state, ..latest.result });
                }
            }
        }

        let status = Self {
            state: if finished_at.is_some() {
                RoundState::Finished
            } else {
                RoundState::Running
            },
            id: Some(round.id),
            started_at: Some(round.started_at),
            finished_at,
            result_at,
            banks: banks
                .iter()
                .map(|(connection, before, result)| {
                    BankStatus::of(connection, before, result.as_ref(), &accounts, is_overdue)
                })
                .collect(),
            ..Self::none()
        };

        let results = banks
            .into_iter()
            .filter_map(|(connection, _, result)| Some((connection.id, result?)))
            .collect();

        Ok((status, results))
    }

    fn none() -> Self {
        Self {
            state: RoundState::None,
            id: None,
            started_at: None,
            finished_at: None,
            banks: Vec::new(),
            others: Vec::new(),
            result_at: None,
            transactions: NewTransactions::default(),
        }
    }
}

/// The connections meeting `condition` the user still has, by name.
async fn connection_rows(user: &User, condition: Condition) -> laravel::Result<Vec<ConnectionRow>> {
    db::table("banking_connections")
        .select(["id", "provider", "aspsp_name", "aspsp_logo", "last_synced_at"])
        .filter(BankingConnection::user_id.eq(user.id) & BankingConnection::not_deleted() & condition)
        .order_by("aspsp_name")
        .order_by("id")
        .get::<ConnectionRow>()
        .await
}

async fn account_rows(user: &User, connection_ids: Vec<Uuid>) -> laravel::Result<Vec<AccountRow>> {
    db::table("accounts")
        .select(["id", "name", "currency_code", "banking_connection_id"])
        .filter(
            Account::banking_connection_id.is_in(connection_ids.into_iter().map(Some))
                & Account::user_id.eq(user.id)
                & Account::not_deleted(),
        )
        .order_by("position")
        .order_by("id")
        .get::<AccountRow>()
        .await
}

impl BankStatus {
    fn of(
        connection: &ConnectionRow,
        before: &Balances,
        result: Option<&BankResult>,
        accounts: &[AccountRow],
        is_overdue: bool,
    ) -> Self {
        let state = match result {
            Some(result) => result.state,
            None if is_overdue => BankState::NoAnswer,
            None => BankState::Waiting,
        };
        let done = result.filter(|result| result.state == BankState::Done);
        let accounts = AccountStatus::of(
            connection,
            accounts,
            done.map(|_| before),
            done.map(|result| &result.balances),
        );

        Self {
            id: connection.id,
            name: connection.aspsp_name.clone(),
            logo: connection.aspsp_logo.clone(),
            state,
            brings_transactions: connection.provider.transaction_source().is_some(),
            user_action: connection.provider.user_action(),
            new_transactions: result.map_or(0, |result| result.new_transactions),
            accounts,
        }
    }
}

impl OtherBank {
    /// Those that have synced and don't need their user, who is told about the broken ones elsewhere.
    /// With what the last sync of each brought, for those it is known of.
    async fn all_but(asked: &[BankStatus], user: &User) -> laravel::Result<(Vec<Self>, BTreeMap<Uuid, BankResult>)> {
        let needing_user = db::table("banking_connections")
            .select(["id"])
            .filter(BankingConnection::user_id.eq(user.id) & BankingConnection::requiring_user_action());
        let connections = active_connections(
            user,
            BankingConnection::last_synced_at.is_not_null()
                & BankingConnection::id.is_not_in(needing_user)
                & BankingConnection::id.is_not_in(asked.iter().map(|bank| bank.id)),
        )
        .await?;
        if connections.is_empty() {
            return Ok((Vec::new(), BTreeMap::new()));
        }

        let ids: Vec<Uuid> = connections.iter().map(|connection| connection.id).collect();
        let balances = balances_of(user.id, &ids).await?;
        let accounts = account_rows(user, ids).await?;
        let scheduled = ScheduledSync::latest_of(&connections).await?;

        let others = connections
            .into_iter()
            .map(|connection| {
                let scheduled = scheduled.get(&connection.id);
                let before = scheduled.map(|scheduled| scheduled.balances_before(&balances));

                Self {
                    accounts: AccountStatus::of(&connection, &accounts, before.as_ref(), Some(&balances)),
                    id: connection.id,
                    name: connection.aspsp_name,
                    logo: connection.aspsp_logo,
                    updated_at: connection.last_synced_at,
                    new_transactions: scheduled.map_or(0, |scheduled| scheduled.result.new_transactions),
                }
            })
            .collect();

        let results = scheduled
            .into_iter()
            .map(|(id, scheduled)| (id, scheduled.result))
            .collect();

        Ok((others, results))
    }
}

impl AccountStatus {
    fn of(
        connection: &ConnectionRow,
        accounts: &[AccountRow],
        before: Option<&Balances>,
        after: Option<&Balances>,
    ) -> Vec<Self> {
        // An amount only stands beside others of the currency the account has now.
        let in_currency = |balances: Option<&Balances>, account: &AccountRow| {
            balances?
                .get(&account.id)
                .filter(|balance| balance.currency == account.currency_code)
                .map(|balance| balance.amount)
        };

        accounts
            .iter()
            .filter(|account| account.banking_connection_id == connection.id)
            .map(|account| Self {
                id: account.id,
                name: account.name.clone(),
                currency: account.currency_code.clone(),
                balance_before: in_currency(before, account),
                balance_after: in_currency(after, account),
            })
            .collect()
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

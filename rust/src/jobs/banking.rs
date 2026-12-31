//! Syncing one bank or broker connection, the sweep that queues it for every connection, the daily
//! digest a sync queues, and walking a connected account's balances again.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use laravel::cache;
use laravel::db;
use laravel::mail;
use laravel::model::{create, update};
use laravel::queue::{Attempt, IntoMiddleware, Queueable, job};
use laravel::str::Uuid;
use laravel::time::{Timestamp, ToSpan};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::actions::open_banking::{SyncFailure, require_user_action};
use crate::enums::{
    BankingConnectionActionReason, BankingConnectionStatus, BankingProvider, BankingSyncLogStatus, BankingSyncTrigger,
    DripEmailType,
};
use crate::locale::translate;
use crate::mail::banking::BankTransactionsSyncedEmail;
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, BankingConnection, BankingSyncLog, MAX_SCHEDULED_RETRIES, User, UserMailLog, model_date};
use crate::parity::PortOf;
use crate::queue::EMAILS;
use crate::queue::middleware::{ReleaseUniqueLock, dispatch_unique, dispatch_unique_pending, release_unique_lock};
use crate::services::banking::app_open_sync::{self, Answer};
use crate::services::banking::enable_banking::EnableBankingProvider;
use crate::services::banking::psu_headers::{self, PsuHeaders};
use crate::services::banking::{
    BankingError, FailedReply, Synced, balance_sync, binance, bitpanda, coinbase, enable_banking_syncer,
    indexa_capital, interactive_brokers, kraken, transport, wise,
};
use crate::services::currency_api::CurrencyApi;
use crate::services::error_tracking;
use crate::services::forecast::recurring;
use crate::support::{loose_casts, strings};

/// The unique lock outlives a worker that died mid-run, comfortably longer than tries × (timeout +
/// backoff); without it a lock lost to a hard kill would stop that connection syncing for good.
const UNIQUE_FOR: Duration = Duration::from_secs(1800);

/// The sync a reconnect or new credentials asked for while another one held the connection's place in
/// the queue, kept for the run that holds it: that one may be using what was just replaced.
#[derive(Serialize, Deserialize)]
struct DroppedSync {
    trigger: BankingSyncTrigger,
    /// Whether a run that started after it is doing its work, and only a later one is still owed.
    taken_on: bool,
}

impl DroppedSync {
    fn key(connection_id: Uuid) -> String {
        format!("banking:dropped-sync:{connection_id}")
    }

    async fn remember(connection_id: Uuid, trigger: BankingSyncTrigger) -> laravel::Result<()> {
        let dropped = Self {
            trigger,
            taken_on: false,
        };

        cache::put(&Self::key(connection_id), &dropped, UNIQUE_FOR).await
    }

    /// The trigger of the sync the connection was asked for last, for a run that starts now to do it.
    async fn take_on(connection_id: Uuid) -> laravel::Result<Option<BankingSyncTrigger>> {
        let key = Self::key(connection_id);
        let Some(mut dropped) = cache::get::<Self>(&key).await? else {
            return Ok(None);
        };
        dropped.taken_on = true;
        cache::put(&key, &dropped, UNIQUE_FOR).await?;

        Ok(Some(dropped.trigger))
    }

    /// Whether the user asked for a sync that no run has taken on.
    async fn is_owed(connection_id: Uuid) -> laravel::Result<bool> {
        let dropped: Option<Self> = cache::get(&Self::key(connection_id)).await?;

        Ok(dropped.is_some_and(|dropped| !dropped.taken_on))
    }

    /// Forgets the connection's sync, and returns its trigger if it is still owed.
    async fn settle(connection_id: Uuid) -> laravel::Result<Option<BankingSyncTrigger>> {
        let dropped: Option<Self> = cache::pull(&Self::key(connection_id)).await?;

        Ok(dropped
            .filter(|dropped| !dropped.taken_on)
            .map(|dropped| dropped.trigger))
    }
}

/// How many attempts a sync gets: the second recovers a fifth of the failed runs, a third almost
/// none, and each one re-syncs every account against a consent the bank meters.
const TRIES: u32 = 2;

/// Response headers logged verbatim on a failure, to tell "the provider said wait N" from our
/// default.
const RATE_LIMIT_HEADERS: [&str; 7] = [
    "Retry-After",
    "RateLimit-Limit",
    "RateLimit-Remaining",
    "RateLimit-Reset",
    "X-RateLimit-Limit",
    "X-RateLimit-Remaining",
    "X-RateLimit-Reset",
];

/// The query parameters of a failed call worth keeping: the window it asked the bank for.
const LOGGED_QUERY_PARAMS: [&str; 3] = ["date_from", "date_to", "strategy"];

/// How a bank words a spent daily allowance (PSD2 budgets unattended access per consent per day),
/// as opposed to a burst limit: matched on the wordings the banks send.
const EXHAUSTED_ALLOWANCE_WORDINGS: [&str; 6] = [
    "daily",
    "access exceeded",
    "accesses exceeded",
    "exceeding the consented",
    "máximo de accesos",
    "màxim d’accessos",
];

/// Syncs a connection's accounts. One run per connection at a time, two attempts 30 seconds apart.
///
/// Every run is recorded in `banking_sync_logs`. A failure is classified: a rate limit backs the
/// connection off without failing the job, a refused credential hands it to the user (out of its
/// scheduled retries), anything else fails the attempt and, on the last one, leaves the connection
/// in Error, spending one of its scheduled retries unless the fault is the provider's or ours.
///
/// A run whose connection was reconnected, given new credentials or disconnected meanwhile is
/// superseded: it leaves the connection alone. The sync the user's action asked for, which this one
/// kept out of the queue, is queued once it ends ([`DroppedSync`]); a run that starts after the action
/// is that sync.
#[derive(Clone, Queueable, Serialize)]
pub struct SyncBankingConnectionJob {
    #[serde(rename = "bankingConnection")]
    pub banking_connection: BankingConnection,
    #[serde(rename = "fullSync")]
    pub full_sync: bool,
    pub trigger: BankingSyncTrigger,
    /// The user's own headers when they started this Enable Banking sync by opening the app: the bank
    /// then counts it as an online fetch. `None` for every other sync, which must stay a background
    /// one, for the other providers, whose business they aren't, and for a job queued before the field
    /// existed.
    #[serde(rename = "psuHeaders", default)]
    pub psu_headers: Option<PsuHeaders>,
}

#[job(tries = 2, backoff = 30.seconds(), timeout = 120.seconds())]
impl SyncBankingConnectionJob {
    async fn handle(self, attempt: &Attempt) -> laravel::Result<()> {
        let id = self.banking_connection.id;
        let mut run = SyncRun {
            connection: self.banking_connection,
            user: None,
            trigger: self.trigger,
            psu_headers: self.psu_headers,
            attempt: attempt.number(),
            started: Instant::now(),
            answer: Answer::Nothing,
            gave_up: false,
        };
        run.take_on_dropped_sync().await?;
        run.user = run.owner().await?;
        run.describe_to_sentry();

        let is_app_open = run.is_app_open();
        let sync = run.sync(self.full_sync, attempt);
        let synced = if is_app_open {
            transport::without_retry_pauses(sync).await
        } else {
            sync.await
        };
        // Even with a retry still to come: the user isn't kept waiting for it.
        run.tell_app_open_round().await;

        // A failed run keeps its place for the retry, and `failed` frees it after the last one.
        if synced.is_ok() && !run.gave_up {
            Self::leave_queue(id).await?;
        }

        synced
    }

    async fn failed(self, error: &laravel::Error, attempt: &Attempt) -> laravel::Result<()> {
        self.died(error, attempt.number()).await
    }
}

impl SyncBankingConnectionJob {
    /// The last resort for a job that died outside `handle`'s own error handling (a timeout, a
    /// worker restart): recorded on its connection unless `handle` already did, and the connection
    /// left in Error without spending its scheduled retries, since none of that is the connection's
    /// fault. Then its place in the queue is freed.
    ///
    /// The job's connection is read again for this, so what tells that the run was superseded is the
    /// sync it kept out of the queue.
    ///
    /// # Errors
    ///
    /// Fails when the connection or its sync log can't be read or written.
    pub async fn died(self, error: &laravel::Error, attempt: u32) -> laravel::Result<()> {
        let id = self.banking_connection.id;
        let connection = BankingConnection::query()
            .filter(BankingConnection::id.eq(id) & BankingConnection::not_deleted())
            .first()
            .await?;
        let Some(connection) = connection else {
            return Self::leave_queue(id).await;
        };

        let run = SyncRun {
            connection,
            user: None,
            trigger: self.trigger,
            psu_headers: self.psu_headers,
            attempt,
            started: Instant::now(),
            answer: Answer::Nothing,
            gave_up: false,
        };
        run.tell_app_open_round().await;

        run.record_death(error).await?;

        Self::leave_queue(id).await
    }

    /// Frees the connection's place in the queue, and gives it to the sync this one kept out.
    async fn leave_queue(id: Uuid) -> laravel::Result<()> {
        release_unique_lock::<Self>(id).await?;
        let Some(trigger) = DroppedSync::settle(id).await? else {
            return Ok(());
        };
        let connection = BankingConnection::query()
            .filter(BankingConnection::id.eq(id) & BankingConnection::not_deleted())
            .first()
            .await?;

        match connection {
            Some(connection) => Self::queue_for(&connection, trigger).await,
            None => Ok(()),
        }
    }

    /// Queues a sync of the connection unless one is already queued or running.
    ///
    /// # Errors
    ///
    /// Fails when the lock or the queue can't be reached.
    pub async fn queue_for(connection: &BankingConnection, trigger: BankingSyncTrigger) -> laravel::Result<()> {
        Self::queue_with(connection, false, trigger).await
    }

    /// [`Self::queue_for`], forcing a full sync when `full_sync`.
    ///
    /// # Errors
    ///
    /// Fails when the lock or the queue can't be reached.
    pub async fn queue_with(
        connection: &BankingConnection,
        full_sync: bool,
        trigger: BankingSyncTrigger,
    ) -> laravel::Result<()> {
        Self {
            banking_connection: connection.clone(),
            full_sync,
            trigger,
            psu_headers: None,
        }
        .queue()
        .await?;

        Ok(())
    }

    /// Queues the sync of a user who just opened the app, an online one with the headers they sent
    /// where the provider takes them, and returns whether it did: not when a sync of the connection is
    /// already queued or running.
    ///
    /// # Errors
    ///
    /// Fails when the lock or the queue can't be reached.
    pub async fn queue_app_opened(connection: &BankingConnection, psu_headers: &PsuHeaders) -> laravel::Result<bool> {
        Self {
            banking_connection: connection.clone(),
            full_sync: false,
            trigger: BankingSyncTrigger::AppOpened,
            psu_headers: connection
                .provider
                .meters_background_access()
                .then(|| psu_headers.clone()),
        }
        .queue()
        .await
    }

    async fn queue(self) -> laravel::Result<bool> {
        let id = self.banking_connection.id;
        let replaces_access = matches!(
            self.trigger,
            BankingSyncTrigger::Reconnect | BankingSyncTrigger::CredentialsUpdated
        );
        if !replaces_access {
            return Ok(dispatch_unique(self, id, UNIQUE_FOR).await?.is_some());
        }
        if dispatch_unique(self.clone(), id, UNIQUE_FOR).await?.is_some() {
            return Ok(true);
        }

        DroppedSync::remember(id, self.trigger).await?;
        // The run in its place may have ended just before it could read that. This one takes it on.
        Ok(dispatch_unique(self, id, UNIQUE_FOR).await?.is_some())
    }
}

impl PortOf for SyncBankingConnectionJob {
    const STORED_CLASS: &'static str = "App\\Jobs\\SyncBankingConnectionJob";
}

/// One attempt of a connection's sync.
struct SyncRun {
    connection: BankingConnection,
    /// The owner, unless they were deleted.
    user: Option<User>,
    trigger: BankingSyncTrigger,
    psu_headers: Option<PsuHeaders>,
    attempt: u32,
    started: Instant,
    /// What the provider gave, for the app to show.
    answer: Answer,
    /// Whether the run failed its job for good, which ends in the job's `failed`.
    gave_up: bool,
}

impl SyncRun {
    /// Tells Sentry which connection a failure is about, and whose it is.
    fn describe_to_sentry(&self) {
        let connection = &self.connection;
        error_tracking::set_tag("banking_connection_id", connection.id);
        error_tracking::set_context(
            "banking_connection",
            Map::from_iter([
                ("id".to_owned(), json!(connection.id)),
                ("provider".to_owned(), json!(connection.provider)),
                ("status".to_owned(), json!(connection.status)),
            ]),
        );
        if let Some(user) = &self.user {
            error_tracking::set_user(user);
        }
    }

    /// Takes on the sync a reconnect or new credentials couldn't queue behind this one, if there is
    /// one: starting after it, this run is that sync. Not an app-open one, which may ask the bank
    /// nothing and is over at its first failure.
    async fn take_on_dropped_sync(&mut self) -> laravel::Result<()> {
        if self.is_app_open() {
            return Ok(());
        }
        if let Some(trigger) = DroppedSync::take_on(self.connection.id).await? {
            self.trigger = trigger;
            // It may have been asked for since the worker loaded the connection.
            self.connection.refresh().await?;
        }

        Ok(())
    }

    /// Whether the user reconnected, saved credentials (even the same ones, fixed at the provider) or
    /// disconnected since the run started.
    async fn is_superseded(&self) -> laravel::Result<bool> {
        Ok(DroppedSync::is_owed(self.connection.id).await? || self.connection.is_superseded().await?)
    }

    async fn owner(&self) -> laravel::Result<Option<User>> {
        User::query()
            .filter(User::id.eq(self.connection.user_id) & User::not_deleted())
            .first()
            .await
    }

    async fn sync(&mut self, full_sync: bool, attempt: &Attempt) -> laravel::Result<()> {
        let synced_at = laravel::now().timestamp();

        if let Some(reason) = self.owner_skip_reason().await? {
            tracing::info!(connection_id = %self.connection.id, reason, "Banking connection skipped for its owner, skipping sync");
            return self
                .log(BankingSyncLogStatus::Skipped, json!({ "reason": reason }))
                .await;
        }
        // Only Enable Banking's consent expires.
        if self.connection.provider == BankingProvider::EnableBanking && self.connection.is_expired() {
            return self.mark_expired().await;
        }
        if !is_syncable(self.connection.status) {
            let status = self.connection.status;
            return self
                .log(
                    BankingSyncLogStatus::Skipped,
                    json!({ "reason": "not_syncable", "status": status }),
                )
                .await;
        }
        if let Some(deferral) = self.deferral().await? {
            return self.log(BankingSyncLogStatus::Skipped, deferral).await;
        }

        let is_first_sync = self.connection.last_synced_at.is_none() || full_sync;
        // What an import brings isn't news.
        let is_scheduled_update = self.trigger == BankingSyncTrigger::Scheduled && !is_first_sync;
        if is_scheduled_update && self.attempt == 1 {
            app_open_sync::start_scheduled(&self.connection, synced_at).await;
        }
        let synced = match self.connection.provider {
            BankingProvider::Wise => wise::sync(&self.connection, is_first_sync).await,
            BankingProvider::IndexaCapital => indexa_capital::sync(&self.connection, is_first_sync).await,
            BankingProvider::Bitpanda => bitpanda::sync(&self.connection, is_first_sync).await,
            BankingProvider::Kraken => kraken::sync(&self.connection, is_first_sync).await,
            BankingProvider::Binance => binance::sync(&self.connection, is_first_sync).await,
            BankingProvider::Coinbase => coinbase::sync(&self.connection, is_first_sync).await,
            BankingProvider::InteractiveBrokers => interactive_brokers::sync(&self.connection, is_first_sync).await,
            BankingProvider::EnableBanking => {
                let provider = EnableBankingProvider::configured()
                    .await?
                    .with_psu_headers(self.psu_headers.clone());
                enable_banking_syncer::sync(&provider, &self.connection, is_first_sync).await
            }
        };
        match synced {
            Ok(Synced {
                metadata,
                balances_given,
            }) => {
                self.answer = balances_given.map_or(Answer::Nothing, Answer::Served);
                self.succeeded(synced_at, metadata).await?;
                if is_scheduled_update {
                    app_open_sync::record_scheduled(&self.connection, &self.answer).await;
                }
                self.forget_recurring_charges(is_first_sync).await
            }
            Err(_) if self.is_superseded().await? => self.log_superseded().await,
            Err(error) if matches!(error.downcast_ref(), Some(BankingError::ExpiredSession(_))) => {
                self.mark_expired().await
            }
            Err(error) => self.handle_failure(error, attempt).await,
        }
    }

    /// Why this run shouldn't reach the bank now, as its sync log's metadata.
    ///
    /// A rate-limit backoff answers a spent background allowance, which an online sync doesn't draw
    /// from. An online sync is held back when it couldn't honestly be sent as one: it would be a
    /// background fetch the user's visit spent.
    async fn deferral(&self) -> laravel::Result<Option<Value>> {
        let Some(psu_headers) = &self.psu_headers else {
            return Ok(self.rate_limit_deferral());
        };
        if !psu_headers.is_fresh() {
            return Ok(Some(json!({ "reason": "psu_headers_stale" })));
        }

        let provider = EnableBankingProvider::configured().await?;
        let required = psu_headers::required_by_bank_of(&self.connection, &provider).await;
        if required.as_ref().is_some_and(|required| psu_headers.covers(required)) {
            return Ok(None);
        }

        Ok(Some(
            json!({ "reason": "psu_headers_unavailable", "required_psu_headers": required }),
        ))
    }

    fn rate_limit_deferral(&self) -> Option<Value> {
        if !self.connection.is_rate_limited() {
            return None;
        }
        let until = self.connection.rate_limited_until.map(model_date::iso8601);
        tracing::info!(connection_id = %self.connection.id, rate_limited_until = until, "Banking connection rate limited, skipping sync");

        Some(json!({ "reason": "rate_limited", "rate_limited_until": until }))
    }

    /// Why the owner rules this sync out: they are gone, or their plan leaves the connection out.
    async fn owner_skip_reason(&self) -> laravel::Result<Option<&'static str>> {
        let Some(user) = &self.user else {
            return Ok(Some("deleted_user"));
        };
        if self.connection.is_off_owners_plan(user).await? {
            return Ok(Some("not_on_plan"));
        }

        Ok(None)
    }

    /// Records a run that ended well.
    ///
    /// An online one leaves a rate-limit backoff as it found it, even when its own balance call was
    /// rate limited: the backoff guards the background allowance, which an online fetch says nothing
    /// about. One that got nothing out of the bank isn't a sync at all: it would hold back the next
    /// scheduled runs, whose silent streak is what expires a consent the bank stopped honouring.
    async fn succeeded(&mut self, synced_at: Timestamp, metadata: Value) -> laravel::Result<()> {
        if self.is_online() && metadata["served_nothing"] == true {
            return self.log(BankingSyncLogStatus::Success, metadata).await;
        }

        let is_online = self.is_online();
        let backoff = if is_online {
            None
        } else {
            self.balance_rate_limit_backoff(&metadata)
        };
        let written = self
            .connection
            .unless_superseded(async |current| {
                update!(current {
                    status: BankingConnectionStatus::Active,
                    last_synced_at: Some(synced_at),
                    error_message: None::<String>,
                    rate_limited_until: if is_online { current.rate_limited_until } else { backoff },
                    consecutive_sync_failures: 0,
                    // Syncing again is what ends a break: the next one emails anew.
                    action_required_reason: None::<BankingConnectionActionReason>,
                })
                .await?;
                Ok(())
            })
            .await?;
        if written.is_none() {
            return self.log_superseded().await;
        }

        self.log(BankingSyncLogStatus::Success, metadata).await
    }

    /// A first or full sync, and one right after the user connected, reconnected, linked or mapped
    /// accounts, brings history in bulk: the recurring charges kept for the connection's spaces
    /// are worked out again on the next visit. A scheduled or manual sync leaves them be.
    async fn forget_recurring_charges(&self, is_first_sync: bool) -> laravel::Result<()> {
        let brings_history = matches!(
            self.trigger,
            BankingSyncTrigger::Connect
                | BankingSyncTrigger::Reconnect
                | BankingSyncTrigger::AccountLinked
                | BankingSyncTrigger::AccountMapping
        );
        if !is_first_sync && !brings_history {
            return Ok(());
        }

        let connection = &self.connection;
        let spaces = Account::query()
            .filter(Account::banking_connection_id.eq(Some(connection.id)) & Account::not_deleted())
            .pluck(Account::space_id)
            .await?;
        for space_id in spaces
            .into_iter()
            .chain([connection.space_id])
            .flatten()
            .collect::<HashSet<_>>()
        {
            recurring::forget(connection.user_id, space_id).await?;
        }

        Ok(())
    }

    /// Marks the connection expired and hands it to the user to reconnect: an expected step of a
    /// consent's life, not a failure.
    async fn mark_expired(&mut self) -> laravel::Result<()> {
        if !self
            .require_user_action(BankingConnectionActionReason::ConsentExpired, None)
            .await?
        {
            return self.log_superseded().await;
        }
        tracing::info!(connection_id = %self.connection.id, "Banking connection expired, skipping sync");

        self.log(BankingSyncLogStatus::Skipped, json!({ "reason": "expired" }))
            .await
    }

    async fn require_user_action(
        &mut self,
        reason: BankingConnectionActionReason,
        failure: Option<SyncFailure>,
    ) -> laravel::Result<bool> {
        require_user_action(&mut self.connection, self.user.as_ref(), reason, failure).await
    }

    /// Records a run whose connection was reconnected, given new credentials or disconnected while it
    /// ran: what it found out is about what was replaced, so it changes nothing.
    async fn log_superseded(&self) -> laravel::Result<()> {
        tracing::info!(connection_id = %self.connection.id, "Banking connection changed during its sync, leaving it alone");

        self.log(BankingSyncLogStatus::Skipped, json!({ "reason": "superseded" }))
            .await
    }

    /// Whether the user started this run by opening the app.
    fn is_app_open(&self) -> bool {
        self.trigger == BankingSyncTrigger::AppOpened
    }

    /// Whether the bank counts this run as an online fetch, outside its background allowance: an
    /// app-open run of a provider that tells them apart.
    fn is_online(&self) -> bool {
        self.psu_headers.is_some()
    }

    /// Ends the connection's part in the round of its user's visit, when that is what started this run.
    async fn tell_app_open_round(&self) {
        if self.is_app_open() {
            app_open_sync::record(&self.connection, &self.answer).await;
        }
    }

    /// Classifies a failed run, records it, and leaves the connection as the classification says.
    ///
    /// An app-open run that fails is only recorded, unless the provider refused our access: the retry
    /// budget is sized for scheduled runs six hours apart, and a user reloading the app would spend it
    /// in an hour. Nor is it retried: the next scheduled run covers it. A rate limit does back the
    /// connection off, unless the run was an online one, which says nothing of the background allowance.
    async fn handle_failure(&mut self, error: laravel::Error, attempt: &Attempt) -> laravel::Result<()> {
        let failure = error.downcast_ref::<BankingError>();
        let status = failure.and_then(BankingError::failed_reply).map(|reply| reply.status());
        let is_auth_error = matches!(status, Some(401 | 403));
        let is_transient = failure.is_some_and(BankingError::is_transient);
        let context = self.failure_context(&error);

        let is_backed_off = status == Some(429) && !self.is_online();
        if self.is_app_open() && !is_auth_error && !is_backed_off {
            let logged = serde_json::Value::Object(context.clone());
            tracing::warn!(context = %logged, "Banking sync failed");
            return self.log_failure(&error, context).await;
        }

        // Reported once the connection gives up: an earlier transient failure is the retry's.
        if self.attempt >= TRIES || is_auth_error {
            let logged = serde_json::Value::Object(context.clone());
            if is_transient {
                tracing::warn!(context = %logged, "Banking sync failed");
            } else {
                tracing::error!(context = %logged, "Banking sync failed");
            }
        }

        if status == Some(429) {
            if !self.apply_rate_limit_backoff(&error, &context).await? {
                return self.log_superseded().await;
            }
            return self.log_failure(&error, context).await;
        }

        self.log_failure(&error, context).await?;

        if is_auth_error {
            // Out of the scheduled rotation until the user acts, one past the budget.
            let refused = SyncFailure {
                message: friendly_error_message(&error),
                consecutive_failures: MAX_SCHEDULED_RETRIES + 1,
            };
            if !self
                .require_user_action(BankingConnectionActionReason::AuthFailed, Some(refused))
                .await?
            {
                return self.log_superseded().await;
            }
            attempt.fail(error);
            self.gave_up = true;
            return Ok(());
        }
        if self.attempt >= TRIES && !self.record_temporary_error(&error).await? {
            return self.log_superseded().await;
        }

        Err(error)
    }

    /// Leaves the connection in Error after its last attempt. A provider outage doesn't spend the
    /// scheduled retries, whose end drops the connection from every future sync; any other failure
    /// spends one, and the last one hands the connection to the user. So does a bank that has kept
    /// rejecting it for over a day, without spending the budget. Returns whether it was written: not
    /// for a superseded run.
    async fn record_temporary_error(&mut self, error: &laravel::Error) -> laravel::Result<bool> {
        let failed_before = self.connection.consecutive_sync_failures;
        let ours_to_wait_out = is_not_the_users_to_fix(error);
        let failure = SyncFailure {
            message: friendly_error_message(error),
            consecutive_failures: if ours_to_wait_out {
                failed_before
            } else {
                failed_before.saturating_add(1)
            },
        };

        if !ours_to_wait_out && failure.consecutive_failures >= MAX_SCHEDULED_RETRIES {
            return self
                .require_user_action(BankingConnectionActionReason::SyncKeepsFailing, Some(failure))
                .await;
        }
        if self.bank_keeps_rejecting(error)? {
            return self
                .require_user_action(BankingConnectionActionReason::BankKeepsRejecting, Some(failure))
                .await;
        }

        let written = self
            .connection
            .unless_superseded(async |current| {
                update!(current {
                    status: current.failing_status(),
                    error_message: Some(failure.message),
                    consecutive_sync_failures: failure.consecutive_failures,
                })
                .await?;
                Ok(())
            })
            .await?;

        Ok(written.is_some())
    }

    /// An Enable Banking connection whose bank has answered `ASPSP_ERROR` for over a day: the
    /// session we hold with it is stuck, and only reconnecting replaces it. One already waiting on
    /// the user keeps the reason it has.
    fn bank_keeps_rejecting(&self, error: &laravel::Error) -> laravel::Result<bool> {
        let Some(BankingError::Transient(failure)) = error.downcast_ref() else {
            return Ok(false);
        };
        let day_ago = laravel::now().timestamp().checked_sub(24.hours())?;

        Ok(failure.is_bank_connector_failure()
            && self.connection.provider == BankingProvider::EnableBanking
            && self.connection.broken_at.is_some_and(|broken_at| broken_at <= day_ago)
            && !self.connection.requires_user_action())
    }

    /// Records a death `handle` didn't, and parks a syncable connection in Error, unless the run
    /// was an app-open one or was superseded.
    async fn record_death(mut self, error: &laravel::Error) -> laravel::Result<()> {
        if !self.already_recorded_this_attempt().await? {
            let metadata = json!({ "reason": "job_died_outside_handle" });
            self.write_log(BankingSyncLogStatus::Failed, Some(error), None, metadata)
                .await?;
        }

        if self.is_app_open()
            || self.connection.status == BankingConnectionStatus::Error
            || !is_syncable(self.connection.status)
        {
            return Ok(());
        }
        if self.is_superseded().await? {
            return self.log_superseded().await;
        }
        let written = self
            .connection
            .unless_superseded(async |current| {
                update!(current {
                    status: BankingConnectionStatus::Error,
                    error_message: Some(translate("The sync did not finish. We will try again later.")),
                })
                .await?;
                Ok(())
            })
            .await?;
        if written.is_none() {
            return self.log_superseded().await;
        }

        Ok(())
    }

    /// Whether the attempt that died already recorded its failure: a failed row for this attempt,
    /// under a minute old. Scheduled cycles are hours apart, so it can only be this one's.
    async fn already_recorded_this_attempt(&self) -> laravel::Result<bool> {
        let minute_ago = laravel::now().timestamp().checked_sub(1.minutes())?;

        BankingSyncLog::query()
            .filter(
                BankingSyncLog::banking_connection_id.eq(self.connection.id)
                    & BankingSyncLog::status.eq(BankingSyncLogStatus::Failed)
                    & BankingSyncLog::attempt.eq(attempt_column(self.attempt))
                    & BankingSyncLog::created_at.ge(minute_ago),
            )
            .exists()
            .await
    }

    /// Backs the connection off until the provider's quota resets. The only failure that records a
    /// message while leaving the status Active, which the connections page reads as waiting for the
    /// bank. Returns whether it was written: not for a superseded run.
    async fn apply_rate_limit_backoff(
        &mut self,
        error: &laravel::Error,
        context: &Map<String, Value>,
    ) -> laravel::Result<bool> {
        let reply = error
            .downcast_ref::<BankingError>()
            .and_then(BankingError::failed_reply);
        let (retry_after, message) = reply.map_or((None, String::new()), |reply| {
            (reply.header("Retry-After").map(ToOwned::to_owned), body_message(&reply))
        });
        let until = backoff_until(retry_after.as_deref(), &message)?;
        let friendly = friendly_error_message(error);
        let written = self
            .connection
            .unless_superseded(async |current| {
                update!(current {
                    rate_limited_until: Some(until),
                    error_message: Some(friendly),
                })
                .await?;
                Ok(())
            })
            .await?;
        if written.is_none() {
            return Ok(false);
        }

        let logged = serde_json::Value::Object(context.clone());
        tracing::warn!(
            context = %logged,
            rate_limited_until = %model_date::iso8601(until),
            "Banking connection rate limited, backing off"
        );

        Ok(true)
    }

    /// The backoff a successful run still carries because the provider rate limited a balance call
    /// after the transactions were in: `None` on every other run, which clears an old one.
    fn balance_rate_limit_backoff(&self, metadata: &Value) -> Option<Timestamp> {
        let rate_limit = metadata.get("balance_rate_limit").filter(|value| value.is_object())?;
        let retry_after = rate_limit["retry_after"].as_str();
        let message = loose_casts::string(&rate_limit["message"]).unwrap_or_default();
        let until = backoff_until(retry_after, &message).ok()?;

        tracing::warn!(
            context = %self.connection.log_context(),
            operation = "balances",
            status_code = 429,
            provider_message = %message,
            retry_after,
            rate_limited_until = %model_date::iso8601(until),
            run_recorded_as = "success",
            "Banking connection rate limited, backing off"
        );

        Some(until)
    }

    /// Everything worth knowing about a failed run, for the log line and the sync log's metadata.
    fn failure_context(&self, error: &laravel::Error) -> Map<String, Value> {
        let failure = error.downcast_ref::<BankingError>();
        let mut context = log_context(&self.connection);
        context.insert("operation".into(), json!(failure.and_then(BankingError::operation)));
        context.insert("error".into(), json!(error_message(error)));
        context.insert("error_class".into(), json!(stored_class(error)));
        context.insert("attempt".into(), json!(self.attempt));
        if let Some(BankingError::Transient(transient)) = failure {
            context.insert("provider".into(), json!(transient.provider));
            context.insert("provider_code".into(), json!(transient.provider_code));
        }
        if let Some(reply) = failure.and_then(BankingError::underlying_reply) {
            context.insert("status_code".into(), json!(reply.status()));
            context.insert("response_body".into(), json!(strings::limit(&reply.text(), 500, "...")));
            context.insert("rate_limit_headers".into(), rate_limit_headers(&reply));
            context.insert("request_window".into(), request_window(reply.url()));
        }

        context
    }

    async fn log_failure(&self, error: &laravel::Error, context: Map<String, Value>) -> laravel::Result<()> {
        let duration = Some(self.duration_ms());
        self.write_log(
            BankingSyncLogStatus::Failed,
            Some(error),
            duration,
            Value::Object(context),
        )
        .await
    }

    async fn log(&self, status: BankingSyncLogStatus, metadata: Value) -> laravel::Result<()> {
        self.write_log(status, None, Some(self.duration_ms()), metadata).await
    }

    /// The row every outcome leaves in the connection's sync history.
    async fn write_log(
        &self,
        status: BankingSyncLogStatus,
        error: Option<&laravel::Error>,
        duration_ms: Option<u32>,
        metadata: Value,
    ) -> laravel::Result<()> {
        create!(BankingSyncLog {
            banking_connection_id: self.connection.id,
            status: status,
            attempt: attempt_column(self.attempt),
            error_message: error.map(error_message),
            error_class: error.map(|error| stored_class(error).to_owned()),
            duration_ms: duration_ms,
            metadata: Some(self.metadata(metadata)),
            created_at: laravel::now().timestamp(),
        })
        .await?;

        Ok(())
    }

    /// The row's metadata: the trigger on every row, so it can be counted without a null branch.
    fn metadata(&self, metadata: Value) -> Value {
        let mut row = Map::new();
        row.insert("trigger".into(), json!(self.trigger));
        if let Value::Object(fields) = metadata {
            row.extend(fields);
        }

        Value::Object(row)
    }

    fn duration_ms(&self) -> u32 {
        let milliseconds = (self.started.elapsed().as_secs_f64() * 1000.0).round();
        // An attempt is cut off after two minutes, far inside u32.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let milliseconds = milliseconds as u32;
        milliseconds
    }
}

/// Active connections sync, and Error ones too: the scheduled sweep retries them.
fn is_syncable(status: BankingConnectionStatus) -> bool {
    matches!(status, BankingConnectionStatus::Active | BankingConnectionStatus::Error)
}

fn attempt_column(attempt: u32) -> u8 {
    u8::try_from(attempt).unwrap_or(u8::MAX)
}

fn log_context(connection: &BankingConnection) -> Map<String, Value> {
    match serde_json::to_value(connection.log_context()) {
        Ok(Value::Object(fields)) => fields,
        _ => Map::new(),
    }
}

fn error_message(error: &laravel::Error) -> String {
    error
        .downcast_ref::<BankingError>()
        .map_or_else(|| error.to_string(), ToString::to_string)
}

/// The class name a failure is recorded under. They are PHP's names, as in the rows the PHP app
/// wrote: `ErrorException` stands for any failure without one of its own.
fn stored_class(error: &laravel::Error) -> &'static str {
    if let Some(failure) = error.downcast_ref::<BankingError>() {
        return failure.stored_class();
    }
    if error.downcast_ref::<laravel::queue::JobTimedOut>().is_some() {
        return "Illuminate\\Queue\\TimeoutExceededException";
    }

    "ErrorException"
}

/// An outage, or our own credentials refused: neither is the user's to fix.
fn is_not_the_users_to_fix(error: &laravel::Error) -> bool {
    matches!(
        error.downcast_ref(),
        Some(BankingError::Transient(_) | BankingError::AppAuthentication(_))
    )
}

/// What to tell the user about a failed sync.
fn friendly_error_message(error: &laravel::Error) -> String {
    let failure = error.downcast_ref::<BankingError>();
    if is_not_the_users_to_fix(error) {
        return translate("The bank provider is temporarily unavailable. We will try syncing again later.");
    }
    let Some(status) = failure.and_then(BankingError::failed_reply).map(|reply| reply.status()) else {
        return translate("An unexpected error occurred during sync. Please try again later.");
    };

    translate(match status {
        429 => "Rate limit exceeded. Please wait a few minutes and try again.",
        401 | 403 => "Authentication failed. Your credentials may have expired or been revoked.",
        500.. => "The provider is experiencing issues. Please try again later.",
        _ => "Failed to sync with the provider. Please try again later.",
    })
}

/// How long to stop asking the provider for, given what its 429 said: its `Retry-After`, the next
/// UTC day for a spent daily allowance, or an hour for a burst limit we know nothing else about.
fn backoff_until(retry_after: Option<&str>, message: &str) -> laravel::Result<Timestamp> {
    let now = laravel::now().timestamp();
    let seconds = retry_after
        .map(|value| Value::String(value.to_owned()))
        .filter(loose_casts::is_numeric)
        .map(|value| loose_casts::int(&value))
        .filter(|seconds| *seconds > 0);

    if let Some(seconds) = seconds {
        return Ok(now.checked_add(seconds.seconds())?);
    }
    if is_exhausted_access_allowance(message) {
        let tomorrow = now
            .to_zoned_datetime(laravel::time::tz::TimeZone::UTC)
            .date()
            .tomorrow()?;
        return Ok(crate::support::dates::utc(
            tomorrow.to_datetime(laravel::time::civil::Time::midnight()),
        ));
    }

    Ok(now.checked_add(1.hours())?)
}

fn is_exhausted_access_allowance(message: &str) -> bool {
    let message = message.to_lowercase();
    EXHAUSTED_ALLOWANCE_WORDINGS
        .iter()
        .any(|wording| message.contains(&wording.to_lowercase()))
}

/// The `message` of a JSON error body, or nothing.
fn body_message(reply: &FailedReply<'_>) -> String {
    match serde_json::from_str::<Value>(&reply.text()) {
        Ok(body @ (Value::Object(_) | Value::Array(_))) => loose_casts::string(&body["message"]).unwrap_or_default(),
        _ => String::new(),
    }
}

/// The provider's own account of the limit it enforces, allow-listed: headers are where a token
/// could ride into a log.
fn rate_limit_headers(reply: &FailedReply<'_>) -> Value {
    let headers: Map<String, Value> = RATE_LIMIT_HEADERS
        .iter()
        .filter_map(|name| {
            let value = reply.header(name).filter(|value| !value.is_empty())?;
            Some(((*name).to_owned(), json!(value)))
        })
        .collect();

    loose_casts::as_decoded_array(&Value::Object(headers))
}

/// The date range the failed call asked the bank for.
fn request_window(url: &str) -> Value {
    let Ok(url) = url::Url::parse(url) else {
        return json!([]);
    };
    let window: Map<String, Value> = LOGGED_QUERY_PARAMS
        .iter()
        .filter_map(|name| {
            let (_, value) = url.query_pairs().filter(|(key, _)| key == name).last()?;
            (!value.is_empty()).then(|| ((*name).to_owned(), json!(value)))
        })
        .collect();

    loose_casts::as_decoded_array(&Value::Object(window))
}

/// The scheduled sweep: queues a sync of every connection the schedule picks up, skipping those
/// that synced in the last three hours (banks cap a consent at four unattended accesses a day,
/// exactly the six-hour cadence) unless it is a full sync, and those their owner's plan leaves
/// out. One attempt: a redelivered sweep must not queue every connection again.
#[derive(Queueable, Serialize)]
pub struct SyncAllBankingConnectionsJob {
    #[serde(rename = "fullSync")]
    pub full_sync: bool,
}

/// A connection that synced successfully this recently is left for the next sweep.
const RECENTLY_SYNCED_HOURS: i64 = 3;

#[job(tries = 1, timeout = 600.seconds())]
impl SyncAllBankingConnectionsJob {
    async fn handle(self) -> laravel::Result<()> {
        let mut eligible = BankingConnection::eligible_for_scheduled_sync() & BankingConnection::not_deleted();
        if !self.full_sync {
            let cutoff = laravel::now().timestamp().checked_sub(RECENTLY_SYNCED_HOURS.hours())?;
            eligible &= BankingConnection::not_synced_since(cutoff) | BankingConnection::consent_expired_while_active();
        }
        let connections = BankingConnection::query()
            .filter(eligible)
            .order_by(BankingConnection::id)
            .get()
            .await?;
        let (mut dispatched, mut off_plan) = (0, 0);

        for connection in connections {
            let owner = User::query()
                .filter(User::id.eq(connection.user_id) & User::not_deleted())
                .first()
                .await?;
            if let Some(owner) = owner
                && connection.is_off_owners_plan(&owner).await?
            {
                off_plan += 1;
                continue;
            }

            SyncBankingConnectionJob::queue_with(&connection, self.full_sync, BankingSyncTrigger::Scheduled).await?;
            dispatched += 1;
        }

        tracing::info!(
            connections = dispatched,
            off_plan,
            full_sync = self.full_sync,
            "Scheduled banking sync dispatched"
        );

        Ok(())
    }
}

impl PortOf for SyncAllBankingConnectionsJob {
    const STORED_CLASS: &'static str = "App\\Jobs\\SyncAllBankingConnectionsJob";
}

/// Rebuilds a Binance account's past balances from its daily snapshots, half a minute after its
/// connection's first sync recorded today's. Unique per account until it ends; a failure is only
/// logged, the connection is left as it is.
#[derive(Queueable, Serialize)]
pub struct SyncBinanceHistoricalBalancesJob {
    pub account: Account,
}

#[job(tries = 3, backoff = [30.seconds(), 120.seconds(), 300.seconds()], timeout = 600.seconds())]
impl SyncBinanceHistoricalBalancesJob {
    fn middleware(&self) -> impl IntoMiddleware {
        ReleaseUniqueLock::new::<Self>(self.unique_id())
    }

    async fn handle(self) -> laravel::Result<()> {
        let Some(connection_id) = self.account.banking_connection_id else {
            return Ok(());
        };
        let connection = BankingConnection::query()
            .filter(BankingConnection::id.eq(connection_id) & BankingConnection::not_deleted())
            .first()
            .await?;
        let Some(connection) = connection.filter(|connection| connection.provider == BankingProvider::Binance) else {
            return Ok(());
        };
        let client = binance::client_of(&connection);

        binance::sync_historical_balances(&self.account, &client, &mut CurrencyApi::default(), true)
            .await
            .map(drop)
    }

    async fn failed(self, error: &laravel::Error) -> laravel::Result<()> {
        self.died(error).await
    }
}

impl SyncBinanceHistoricalBalancesJob {
    /// Queues the job for `account`, 30 seconds out, unless one for it is already waiting.
    ///
    /// # Errors
    ///
    /// Fails when the lock or the queue can't be reached.
    pub async fn queue(account: Account) -> laravel::Result<()> {
        let job = Self { account };
        let unique_id = job.unique_id();
        dispatch_unique_pending(job.dispatch().delay(30.seconds()), unique_id, Duration::ZERO).await?;

        Ok(())
    }

    /// The failure is logged and the lock freed; the connection is left as it is.
    ///
    /// # Errors
    ///
    /// Fails when the lock can't be released.
    pub async fn died(self, error: &laravel::Error) -> laravel::Result<()> {
        tracing::error!(account_id = %self.account.id, error = %error, "Binance historical balance sync failed");

        release_unique_lock::<Self>(self.unique_id()).await
    }

    fn unique_id(&self) -> String {
        format!("binance-historical-{}", self.account.id)
    }
}

impl PortOf for SyncBinanceHistoricalBalancesJob {
    const STORED_CLASS: &'static str = "App\\Jobs\\SyncBinanceHistoricalBalancesJob";
}

/// The day's digest of the transactions the banks sent the user since the last one, once a day per
/// user, never between 23:00 and 08:00 their time. Unique per user and report date.
#[derive(Queueable, Serialize)]
pub struct SendDailyBankTransactionsSyncedEmailJob {
    pub user: User,
    #[serde(rename = "reportDate")]
    pub report_date: String,
}

#[job(tries = 5, backoff = [2.seconds(), 5.seconds(), 10.seconds(), 30.seconds()], queue = "emails")]
impl SendDailyBankTransactionsSyncedEmailJob {
    async fn handle(self, attempt: &Attempt) -> laravel::Result<()> {
        let unique_id = self.unique_id();
        let released = self.send(attempt).await?;
        if !released {
            release_unique_lock::<Self>(unique_id).await?;
        }

        Ok(())
    }

    async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        release_unique_lock::<Self>(self.unique_id()).await
    }
}

impl SendDailyBankTransactionsSyncedEmailJob {
    /// Queues the digest for `user` unless one for the same report date is already queued.
    ///
    /// # Errors
    ///
    /// Fails when the lock or the queue can't be reached.
    pub async fn queue(user: User, report_date: String) -> laravel::Result<()> {
        let job = Self { user, report_date };
        let unique_id = job.unique_id();
        dispatch_unique(job, unique_id, Duration::ZERO).await?;

        Ok(())
    }

    fn unique_id(&self) -> String {
        format!("{}:{}", self.user.id, self.report_date)
    }

    /// Sends the digest when it is due, and returns whether the job released itself to wait out
    /// the user's night.
    async fn send(&self, attempt: &Attempt) -> laravel::Result<bool> {
        let mut user = self.user.clone();
        user.load(User::setting).await?;
        if !user.can_receive_emails().await? || !user.wants_bank_transactions_synced_email() {
            return Ok(false);
        }

        let local_report_date = user.local_today().to_string();
        let last_sent = UserMailLog::query()
            .filter(
                UserMailLog::user_id.eq(user.id) & UserMailLog::email_type.eq(DripEmailType::BankTransactionsSynced),
            )
            .order_by(UserMailLog::sent_at.desc())
            .first()
            .await?;
        if last_sent
            .as_ref()
            .is_some_and(|log| log.email_identifier == local_report_date)
        {
            return Ok(false);
        }
        if let Some(delay) = quiet_hours_delay(&user)? {
            attempt.release(delay);
            return Ok(true);
        }

        let per_bank = pending_transactions_per_bank(&user, last_sent.map(|log| log.sent_at)).await?;
        let total: i64 = per_bank.values().map(loose_casts::int).sum();
        if total == 0 {
            return Ok(false);
        }

        let mail = BankTransactionsSyncedEmail {
            user: user.clone(),
            total_transactions: total,
            transactions_per_bank: per_bank,
        };
        mail::to((user.email.as_str(), user.name.as_str()))
            .queue(mail)
            .on_queue(EMAILS)
            .await?;
        create!(UserMailLog {
            user_id: user.id,
            email_type: DripEmailType::BankTransactionsSynced,
            email_identifier: local_report_date,
            sent_at: laravel::now().timestamp(),
        })
        .await?;

        Ok(false)
    }
}

impl PortOf for SendDailyBankTransactionsSyncedEmailJob {
    const STORED_CLASS: &'static str = "App\\Jobs\\SendDailyBankTransactionsSyncedEmailJob";
}

/// How long until 08:00 on the user's wall clock when it is night there (23:00 to 08:00), at least
/// a second; none for a user without a valid timezone.
fn quiet_hours_delay(user: &User) -> laravel::Result<Option<Duration>> {
    let Some(timezone) = user.valid_timezone() else {
        return Ok(None);
    };
    let local_now = laravel::now().with_time_zone(timezone);
    let hour = local_now.hour();
    if (8..23).contains(&hour) {
        return Ok(None);
    }
    let day = if hour >= 23 {
        local_now.date().tomorrow()?
    } else {
        local_now.date()
    };
    let next_allowed = day
        .to_datetime(laravel::time::civil::time(8, 0, 0, 0))
        .to_zoned_datetime(local_now.time_zone().clone())?;
    let seconds = next_allowed.timestamp().as_second() - local_now.timestamp().as_second();

    Ok(Some(Duration::from_secs(u64::try_from(seconds.max(1))?)))
}

#[derive(db::FromRow)]
struct BankCount {
    bank_name: Option<String>,
    total: i64,
}

/// The bank transactions written since `since` (the last digest) on connections past their email
/// cutoff, the user's own split parts left out, counted by bank name, sorted by it.
async fn pending_transactions_per_bank(user: &User, since: Option<Timestamp>) -> laravel::Result<Map<String, Value>> {
    let (user_id, source) = (user.id, crate::enums::TransactionSource::EnableBanking);
    let since = since.map(|since| since.strftime("%Y-%m-%d %H:%M:%S").to_string());
    let rows = db::query!(
        "SELECT banks.name AS bank_name, CAST(COUNT(*) AS SIGNED) AS total
         FROM transactions
         JOIN accounts ON accounts.id = transactions.account_id AND accounts.deleted_at IS NULL
         JOIN banking_connections ON banking_connections.id = accounts.banking_connection_id
             AND banking_connections.deleted_at IS NULL
         LEFT JOIN banks ON banks.id = accounts.bank_id AND banks.deleted_at IS NULL
         WHERE transactions.user_id = {user_id} AND transactions.source = {source}
           AND transactions.split_parent_id IS NULL AND transactions.deleted_at IS NULL
           AND ({since} IS NULL OR transactions.created_at > {since})
           AND (banking_connections.bank_transactions_email_cutoff_at IS NULL
                OR banking_connections.bank_transactions_email_cutoff_at < transactions.created_at)
         GROUP BY banks.name"
    )
    .select_as::<BankCount>()
    .await?;

    let unknown = translate("Unknown Bank");
    let mut counts: Vec<(String, i64)> = Vec::new();
    for row in rows {
        let name = row.bank_name.unwrap_or_else(|| unknown.clone());
        match counts.iter_mut().find(|(bank, _)| *bank == name) {
            Some((_, total)) => *total += row.total,
            None => counts.push((name, row.total)),
        }
    }
    counts.sort_by(|(left, _), (right, _)| left.cmp(right));

    Ok(counts.into_iter().map(|(bank, total)| (bank, json!(total))).collect())
}

/// Rebuilds a connected account's derived balance history once transactions land on days it
/// already covers: an import posts one row at a time, and one run per account at a time
/// collapses its dispatches into one. A dispatch that no longer applies (the
/// account gone or disconnected since) does nothing.
#[derive(Queueable, Serialize)]
pub struct RecalculateHistoricalBalancesJob {
    pub account: Account,
}

#[job]
impl RecalculateHistoricalBalancesJob {
    fn middleware(&self) -> impl IntoMiddleware {
        ReleaseUniqueLock::new::<Self>(self.account.id)
    }

    async fn handle(self) -> laravel::Result<()> {
        // A deleted account still connected walks too.
        let account = Account::query().filter(Account::id.eq(self.account.id)).first().await?;
        match account {
            Some(account) if account.is_connected() => balance_sync::calculate_historical_balances(&account).await,
            _ => Ok(()),
        }
    }

    async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        release_unique_lock::<Self>(self.account.id).await
    }
}

impl RecalculateHistoricalBalancesJob {
    /// Queues a walk of the account's balances unless one is already queued or running.
    ///
    /// # Errors
    ///
    /// Fails when the lock or the queue can't be reached.
    pub async fn queue_for(account: &Account) -> laravel::Result<()> {
        let job = Self {
            account: account.clone(),
        };
        dispatch_unique(job, account.id, Duration::ZERO).await?;

        Ok(())
    }
}

impl PortOf for RecalculateHistoricalBalancesJob {
    const STORED_CLASS: &'static str = "App\\Jobs\\RecalculateHistoricalBalancesJob";
}

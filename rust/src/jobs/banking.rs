//! `App\Jobs\SyncBankingConnectionJob`: syncing one bank or broker connection, and
//! `RecalculateHistoricalBalancesJob`: walking a connected account's balances again.

use std::time::Duration;

use laravel::queue::{IntoMiddleware, Queueable, job};
use serde::Serialize;

use crate::enums::BankingSyncTrigger;
use crate::models::{Account, BankingConnection};
use crate::parity::PortOf;
use crate::queue::middleware::{ReleaseUniqueLock, dispatch_unique, release_unique_lock};
use crate::services::banking::balance_sync;

/// The unique lock outlives a worker that died mid-run, comfortably longer than tries × (timeout +
/// backoff); without it a lock lost to a hard kill would stop that connection syncing for good.
const UNIQUE_FOR: Duration = Duration::from_secs(1800);

/// Syncs a connection's accounts. One run per connection at a time (`ShouldBeUnique`), two
/// attempts 30 seconds apart: the third recovered 1% of runs and spends the bank's metered
/// allowance the next cycle needs.
// @parity job:App\Jobs\SyncBankingConnectionJob partial
// TODO(D2b): the sync itself (syncers, failure budget, sync logs and the expired/auth-failed mails).
#[derive(Queueable, Serialize)]
pub struct SyncBankingConnectionJob {
    #[serde(rename = "bankingConnection")]
    pub banking_connection: BankingConnection,
    #[serde(rename = "fullSync")]
    pub full_sync: bool,
    pub trigger: BankingSyncTrigger,
}

#[job(tries = 2, backoff = 30.seconds(), timeout = 120.seconds())]
impl SyncBankingConnectionJob {
    fn middleware(&self) -> impl IntoMiddleware {
        ReleaseUniqueLock::new::<Self>(self.banking_connection.id)
    }

    /// Fails until the sync engine is ported (D2b), so a Rust worker never reports a sync it
    /// didn't make: the job lands in the failed jobs instead of vanishing.
    async fn handle(self) -> laravel::Result<()> {
        Err(laravel::Error::msg(format!(
            "the banking sync of connection {} is not ported to Rust yet",
            self.banking_connection.id
        )))
    }

    async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        release_unique_lock::<Self>(self.banking_connection.id).await
    }
}

impl SyncBankingConnectionJob {
    /// Queues a sync of the connection unless one is already queued or running.
    ///
    /// # Errors
    ///
    /// Fails when the lock or the queue can't be reached.
    pub async fn queue_for(connection: &BankingConnection, trigger: BankingSyncTrigger) -> laravel::Result<()> {
        let job = Self {
            banking_connection: connection.clone(),
            full_sync: false,
            trigger,
        };
        dispatch_unique(job, connection.id, UNIQUE_FOR).await?;

        Ok(())
    }
}

impl PortOf for SyncBankingConnectionJob {
    const PHP_CLASS: &'static str = "App\\Jobs\\SyncBankingConnectionJob";
}

/// Rebuilds a connected account's derived balance history once transactions land on days it
/// already covers: an import posts one row at a time, and one run per account at a time
/// (`ShouldBeUnique`) collapses its dispatches into one. A dispatch that no longer applies (the
/// account gone or disconnected since) does nothing.
// @parity job:App\Jobs\RecalculateHistoricalBalancesJob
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
        // `fresh()` reads past the soft-delete scope: a deleted account still connected walks.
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
    const PHP_CLASS: &'static str = "App\\Jobs\\RecalculateHistoricalBalancesJob";
}

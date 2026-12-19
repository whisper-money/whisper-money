//! `App\Services\Banking\Sync\EnableBankingSyncer`: one run of an Enable Banking connection, every
//! account's balance and transactions, with the run's facts for the sync log.

use laravel::db::{self, FromRow};
use laravel::model::update;
use laravel::time::civil::Date;
use serde_json::{Map, Value, json};

use super::enable_banking::EnableBankingProvider;
use super::transaction_sync::{self, SyncWindow};
use super::{BankingError, TransientFailure, balance_sync};
use crate::enums::TransactionSource;
use crate::jobs::banking::SendDailyBankTransactionsSyncedEmailJob;
use crate::locale::translate;
use crate::models::{Account, BankingConnection};
use crate::parity;
use crate::support::{dates, php_str, php_value};

/// Days of already-synced history asked for again on every run: banks post transactions with
/// value dates in the past, so starting exactly at the watermark would miss them.
const WATERMARK_OVERLAP_DAYS: i64 = 3;

/// A window reaching further back than this asks for the `longest` strategy: banks refuse wide
/// unattended windows, and the narrowing retry would skip the history in between for good.
const SHORT_WINDOW_DAYS: i64 = 90;

/// The banks whose transaction pages are budgeted, and the default for the others (none).
// @parity config:banking.transaction_page_budget
fn default_page_budgets() -> Value {
    json!({ "default": null, "Trade Republic": 10 })
}

/// Syncs every account of `connection`, balances first, and returns the run's metadata for the
/// sync log. `balance_rate_limit` is the one key the job acts on: what the provider's 429 on a
/// balance call said, when the run is still worth keeping.
///
/// # Errors
///
/// The first account's transient transaction failure once every account had its turn, an expired
/// session that isn't just one stale account, or anything that ends the run early.
pub async fn sync(
    provider: &EnableBankingProvider,
    connection: &BankingConnection,
    is_first_sync: bool,
) -> laravel::Result<Value> {
    let mut accounts = connection.accounts().order_by(Account::id).get().await?;
    let page_budget = page_budget(connection).await?;
    let mut run = Run::default();

    for account in &mut accounts {
        if let Err(error) = run
            .account(provider, connection, account, is_first_sync, page_budget)
            .await
        {
            log_aborted_sync(connection, &error, &run, accounts.len());
            return Err(error);
        }
    }

    // Reported once every account has had its turn: the run still fails, but the accounts behind
    // the failing one were attempted.
    if let Some(failure) = run.transaction_failure {
        return Err(BankingError::Transient(failure).into());
    }

    notify_run_completed(connection, &accounts, is_first_sync).await?;

    Ok(json!({
        "transactions_synced": run.transactions_synced(),
        "transactions_per_bank": php_value::as_php_array(&Value::Object(run.transactions_per_bank)),
        "balance_failed": run.balance_failed,
        "balance_rate_limit": run.balance_rate_limit.as_ref().map(rate_limit_facts),
    }))
}

#[derive(Default)]
struct Run {
    transactions_per_bank: Map<String, Value>,
    balance_failed: u32,
    balance_rate_limit: Option<laravel::http::client::Response>,
    transaction_failure: Option<TransientFailure>,
    accounts_attempted: usize,
}

impl Run {
    async fn account(
        &mut self,
        provider: &EnableBankingProvider,
        connection: &BankingConnection,
        account: &mut Account,
        is_first_sync: bool,
        page_budget: usize,
    ) -> laravel::Result<()> {
        self.accounts_attempted += 1;
        let (date_from, date_to, strategy) = resolve_window(connection, account, is_first_sync).await?;
        // Read before the balance sync below writes today's row.
        let owed_backfill = owes_historical_balances(account, is_first_sync).await?;

        // Balances first: the paginated transactions call is what spends the consent's daily
        // allowance and what throws, so a balance call queued behind it never happens.
        let balance_synced = self.sync_balances(provider, connection, account).await?;
        if !balance_synced {
            self.balance_failed += 1;
        }

        let window = SyncWindow {
            date_from,
            date_to: &date_to,
            strategy: strategy.as_deref(),
            save_daily_balances: !account.is_linked(),
            page_budget,
        };
        let created = match transaction_sync::sync(provider, account, window).await {
            Ok(created) => created,
            Err(error) => match error.downcast_ref::<BankingError>() {
                Some(BankingError::ExpiredSession(_)) => {
                    return unlink_account_outside_session(provider, connection, account, error).await;
                }
                Some(failure @ (BankingError::InaccessibleAccount(_) | BankingError::WrongPeriod(_))) => {
                    tracing::warn!(
                        context = ?serde_json::to_value(connection.log_context()).ok(),
                        account_id = %account.id,
                        reason = failure.php_class(),
                        "Skipping unsyncable EnableBanking account during sync"
                    );
                    return Ok(());
                }
                // Once an account failed, the run only goes on to try the rest: PHP's `??=` doesn't
                // look at later failures at all.
                Some(BankingError::Transient(_)) if self.transaction_failure.is_some() => 0,
                Some(BankingError::Transient(failure)) => {
                    // Only a reply with a status says something about this account: a provider
                    // that never answered won't answer for the next one either.
                    if failure.status_code.is_none() {
                        return Err(error);
                    }
                    tracing::warn!(
                        context = ?serde_json::to_value(connection.log_context()).ok(),
                        account_id = %account.id,
                        status_code = failure.status_code,
                        provider_code = ?failure.provider_code,
                        operation = ?failure.operation,
                        error = %failure.message,
                        "EnableBanking transaction sync failed for one account, continuing"
                    );
                    self.transaction_failure = Some(failure.clone());
                    0
                }
                _ => return Err(error),
            },
        };

        if created > 0 {
            self.tally(account, created).await?;
        }
        // Local arithmetic over the rows just imported, so it follows them; derived data, so a
        // failure doesn't end the run.
        if owed_backfill
            && balance_synced
            && let Err(error) = balance_sync::calculate_historical_balances(account).await
        {
            tracing::warn!(
                context = ?serde_json::to_value(connection.log_context()).ok(),
                account_id = %account.id,
                error = %error,
                "EnableBanking historical balance backfill failed, continuing"
            );
        }

        Ok(())
    }

    /// Fetches one account's balances, tolerating a provider that won't serve them: only an expired
    /// session that isn't just this account's ends the run. A 429 is kept for the job's backoff, and
    /// once one came back the allowance is spent for the whole consent, so no further call is made.
    async fn sync_balances(
        &mut self,
        provider: &EnableBankingProvider,
        connection: &BankingConnection,
        account: &mut Account,
    ) -> laravel::Result<bool> {
        if self.balance_rate_limit.is_some() {
            return Ok(false);
        }
        let Err(error) = balance_sync::sync(provider, account).await else {
            return Ok(true);
        };
        let failure = error.downcast_ref::<BankingError>();
        if matches!(failure, Some(BankingError::ExpiredSession(_))) {
            unlink_account_outside_session(provider, connection, account, error).await?;
            return Ok(false);
        }
        let response = failure.and_then(BankingError::response);
        if let Some(response) = response.filter(|response| response.status() == 429) {
            self.balance_rate_limit = Some(response.clone());
        }

        tracing::warn!(
            context = ?serde_json::to_value(connection.log_context()).ok(),
            account_id = %account.id,
            operation = "balances",
            reason = failure.map_or("error", BankingError::php_class),
            status_code = response.map(|response| response.status().as_u16()),
            rate_limited = self.balance_rate_limit.is_some(),
            error = %error,
            "EnableBanking balance sync failed, continuing"
        );

        Ok(false)
    }

    /// Counts what one account imported under the bank it came from.
    async fn tally(&mut self, account: &Account, created: usize) -> laravel::Result<()> {
        let bank = account.bank().first().await?;
        let name = bank.map_or_else(|| translate("Unknown Bank"), |bank| bank.name);
        let count = self.transactions_per_bank.get(&name).map_or(0, php_value::int);
        self.transactions_per_bank
            .insert(name, json!(count + i64::try_from(created)?));

        Ok(())
    }

    fn transactions_synced(&self) -> i64 {
        self.transactions_per_bank.values().map(php_value::int).sum()
    }
}

/// What the run had got done when it died, for the warning PHP logs. An expired session is the
/// job's to record, not a failure worth a second warning.
fn log_aborted_sync(connection: &BankingConnection, error: &laravel::Error, run: &Run, accounts_total: usize) {
    let failure = error.downcast_ref::<BankingError>();
    if matches!(failure, Some(BankingError::ExpiredSession(_))) {
        return;
    }

    tracing::warn!(
        context = ?serde_json::to_value(connection.log_context()).ok(),
        accounts_attempted = run.accounts_attempted,
        accounts_total,
        transactions_synced = run.transactions_synced(),
        balance_failed = run.balance_failed,
        balance_rate_limited = run.balance_rate_limit.is_some(),
        operation = ?failure.and_then(BankingError::operation),
        status_code = failure
            .and_then(BankingError::response)
            .map(|response| response.status().as_u16()),
        reason = failure.map_or("error", BankingError::php_class),
        error = %error,
        "EnableBanking sync aborted mid-run"
    );
}

/// The window to ask the bank for, `Y-m-d` to `Y-m-d`, and the strategy a window that wide needs.
async fn resolve_window(
    connection: &BankingConnection,
    account: &Account,
    is_first_sync: bool,
) -> laravel::Result<(String, String, Option<String>)> {
    // A run the page budget cut short is picked up where it stopped: pages come newest first, so
    // the window ends there, and it asks for the full history again because the watermark has
    // already moved past it. Unless the full window has since closed over the marker.
    if let Some(resume_before) = resume_point(account, is_first_sync).await? {
        let date_from = resolve_date_from(account, &resume_before, true).await?;
        if date_from < resume_before {
            let strategy = strategy_for(&date_from);
            return Ok((date_from, resume_before, strategy));
        }
    }

    // A first sync of a connection that synced before can only be a `--full` resync.
    let force_full_window = is_first_sync && connection.last_synced_at.is_some();
    let date_to = laravel::now().date().to_string();
    let date_from = resolve_date_from(account, &date_to, force_full_window).await?;
    let strategy = strategy_for(&date_from);

    Ok((date_from, date_to, strategy))
}

/// Where a run the page budget cut short left this account's history, unless the account already
/// holds that span, which would only spend the run on history the dedup throws away.
async fn resume_point(account: &Account, is_first_sync: bool) -> laravel::Result<Option<String>> {
    if is_first_sync {
        return Ok(None);
    }
    let Some(marker) = account.transactions_paginate_before else {
        return Ok(None);
    };
    if account.has_synced_transactions_before(marker).await? {
        return Ok(None);
    }

    Ok(Some(marker.to_string()))
}

fn strategy_for(date_from: &str) -> Option<String> {
    let short_window_starts = laravel::now()
        .date()
        .checked_sub(laravel::time::ToSpan::days(SHORT_WINDOW_DAYS))
        .map(|day| day.to_string())
        .unwrap_or_default();

    (date_from < short_window_starts.as_str()).then(|| "longest".to_owned())
}

/// How many transaction pages one account may cost this connection's bank:
/// `banking.transaction_page_budget`, by the bank's name or `default`; unbudgeted otherwise.
async fn page_budget(connection: &BankingConnection) -> laravel::Result<usize> {
    let budgets: Value = parity::config("banking.transaction_page_budget", default_page_budgets).await?;
    let budget = [connection.aspsp_name.as_str(), "default"]
        .into_iter()
        .map(|key| &budgets[key])
        .find(|budget| !budget.is_null());

    Ok(budget
        .and_then(Value::as_i64)
        .filter(|budget| *budget > 0)
        .and_then(|budget| usize::try_from(budget).ok())
        .unwrap_or(usize::MAX))
}

/// Start of the window: just before the latest movement the bank sent, or a year back when it never
/// sent one. Only bank rows move the watermark, trashed ones included, at the date the bank gave
/// them; a row dated past `date_to` (a standing order) starts the overlap at today.
async fn resolve_date_from(account: &Account, date_to: &str, force_full_window: bool) -> laravel::Result<String> {
    let today = laravel::now().date();
    let watermark = if force_full_window {
        None
    } else {
        latest_bank_date(account).await?
    };
    let Some(watermark) = watermark else {
        return Ok(dates::add_months_overflowing(today, -12).to_string());
    };
    let start = if watermark.to_string().as_str() > date_to {
        today
    } else {
        watermark
    };

    Ok(start
        .checked_sub(laravel::time::ToSpan::days(WATERMARK_OVERLAP_DAYS))?
        .to_string())
}

#[derive(FromRow)]
struct Watermark {
    latest: Option<Date>,
}

async fn latest_bank_date(account: &Account) -> laravel::Result<Option<Date>> {
    let (account_id, source) = (account.id, TransactionSource::EnableBanking);
    let row: Option<Watermark> = db::query!(
        "SELECT MAX(COALESCE(source_date, transaction_date)) AS latest FROM transactions
         WHERE account_id = {account_id} AND source = {source}"
    )
    .select_one_as::<Watermark>()
    .await?;

    Ok(row.and_then(|row| row.latest))
}

/// Whether the account is still owed the daily balances derived from its transactions: on a first
/// sync, or while it has none. A linked account's balances are its counterpart's.
async fn owes_historical_balances(account: &Account, is_first_sync: bool) -> laravel::Result<bool> {
    if account.is_linked() {
        return Ok(false);
    }

    Ok(is_first_sync || !account.balances().exists().await?)
}

/// Unlinks an account the connection's session no longer covers, or hands `error` back when the
/// session itself is gone. Enable Banking answers a uid of an earlier session with the same 401 it
/// gives a closed session, so one account left on its old uid would otherwise expire the whole
/// connection.
async fn unlink_account_outside_session(
    provider: &EnableBankingProvider,
    connection: &BankingConnection,
    account: &mut Account,
    error: laravel::Error,
) -> laravel::Result<()> {
    if !session_serves_without(provider, connection, account).await {
        return Err(error);
    }
    update!(account {
        external_account_id: None::<String>,
    })
    .await?;

    tracing::warn!(
        context = ?serde_json::to_value(connection.log_context()).ok(),
        account_id = %account.id,
        "Unlinked an EnableBanking account its session no longer covers"
    );

    Ok(())
}

/// Whether the connection's session is still authorized and lists accounts, none of them this one.
/// A lookup that fails, or a reply that breaks the provider's shape, reads as no.
async fn session_serves_without(
    provider: &EnableBankingProvider,
    connection: &BankingConnection,
    account: &Account,
) -> bool {
    let Some(session_id) = connection
        .session_id
        .as_deref()
        .filter(|id| !id.is_empty() && *id != "0")
    else {
        return false;
    };
    let Ok(session) = provider.session(session_id).await else {
        return false;
    };
    let (Some(accounts), Some(status)) = (session.get("accounts"), session.get("status")) else {
        return false;
    };
    let uids: Vec<&Value> = php_items(accounts)
        .map(|item| match item {
            Value::Object(fields) => fields.get("uid").unwrap_or(&Value::Null),
            Value::Array(_) => &Value::Null,
            other => other,
        })
        .filter(|uid| php_value::bool(uid))
        .collect();
    let external_id = account.external_account_id.clone().map(Value::String);

    status == "AUTHORIZED" && !uids.is_empty() && !uids.iter().any(|uid| Some(*uid) == external_id.as_ref())
}

/// `collect($value)`: a list's items, an object's values, nothing for null, a scalar on its own.
fn php_items(value: &Value) -> Box<dyn Iterator<Item = &Value> + Send + '_> {
    match value {
        Value::Null => Box::new(std::iter::empty()),
        Value::Array(items) => Box::new(items.iter()),
        Value::Object(fields) => Box::new(fields.values()),
        scalar => Box::new(std::iter::once(scalar)),
    }
}

/// What a completed run leaves behind: the cutoff that keeps the daily email from announcing a whole
/// imported history as today's news (on a first sync, and while history is still being walked
/// back), or the daily email itself.
async fn notify_run_completed(
    connection: &BankingConnection,
    accounts: &[Account],
    is_first_sync: bool,
) -> laravel::Result<()> {
    let backfilling = accounts
        .iter()
        .any(|account| account.transactions_paginate_before.is_some());
    if is_first_sync || backfilling {
        let mut connection = connection.clone();
        update!(connection {
            bank_transactions_email_cutoff_at: Some(laravel::now().timestamp()),
        })
        .await?;
        return Ok(());
    }

    if let Some(user) = connection.user().first().await?
        && user.can_receive_emails().await?
    {
        SendDailyBankTransactionsSyncedEmailJob::queue(user, laravel::now().date().to_string()).await?;
    }

    Ok(())
}

/// What the provider's 429 said, in the JSON-safe shape the job's backoff reads.
fn rate_limit_facts(response: &laravel::http::client::Response) -> Value {
    let message = match response.json::<Value>() {
        Ok(body @ (Value::Object(_) | Value::Array(_))) => {
            php_str::limit(&php_value::string(&body["message"]).unwrap_or_default(), 500, "...")
        }
        _ => String::new(),
    };

    json!({
        // `?: null`: PHP takes "0" for false too.
        "retry_after": response.header("Retry-After").filter(|value| !value.is_empty() && *value != "0"),
        "message": message,
    })
}

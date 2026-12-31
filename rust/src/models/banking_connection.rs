//! The `banking_connections` table.

use std::fmt;

use laravel::crypt::Encrypted;
use laravel::db::{self, Builder, Condition, FromRow, col};
use laravel::model::{
    BelongsTo, Changes, Draft, Faker, HasMany, HasOne, Hooks, IntoCreate, Relation, create, factory, model, update,
};
use laravel::str::Uuid;
use laravel::time::{Timestamp, ToSpan};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::accounts::Accounts;
use crate::enums::{
    BankingConnectionActionReason, BankingConnectionStatus, BankingConnectionUserAction, BankingProvider, PlanFeature,
};
use crate::models::concerns::{self, BelongsToSpace, SoftDeletes};
use crate::models::{Account, BankingSyncLog, Space, User, model_date};

/// How many days before `valid_until` the consent counts as expiring soon: the window in which
/// the user is warned and offered an early renewal.
pub const EXPIRY_WARNING_DAYS: i64 = 7;

/// How many failed scheduled syncs in a row an errored connection gets before it waits for the
/// user (`SyncBankingConnectionJob::MAX_SCHEDULED_RETRIES`).
pub const MAX_SCHEDULED_RETRIES: u8 = 3;

/// How long a broken connection the user started reconnecting may stay Pending before it counts as
/// broken again. Nothing else writes a Pending connection, so `updated_at` is when it started.
pub const ABANDONED_RECONNECT_GRACE_MINUTES: i64 = 5;

/// A row of `banking_connections`: a user's link to a bank or broker through a provider.
///
/// The provider credentials are encrypted with the app key in the format of Laravel's `encrypted`
/// cast, which the rows the PHP app wrote hold. Rows are soft-deleted: a query must add
/// [`BankingConnection::not_deleted`] itself.
#[model(hooks)]
pub struct BankingConnection {
    pub id: Uuid,
    pub user_id: Uuid,
    pub provider: BankingProvider,
    #[serde(skip)]
    pub authorization_id: Option<String>,
    #[serde(skip)]
    pub state_token: Option<String>,
    #[serde(skip)]
    pub session_id: Option<String>,
    #[serde(skip)]
    pub api_token: Option<Encrypted<String>>,
    #[serde(skip)]
    pub api_secret: Option<Encrypted<String>>,
    pub aspsp_name: String,
    pub aspsp_country: String,
    pub aspsp_logo: Option<String>,
    /// Superseded by [`BankingConnection::is_beta`]; kept only until the column is dropped.
    #[serde(skip)]
    pub aspsp_beta: Option<bool>,
    pub status: BankingConnectionStatus,
    #[serde(serialize_with = "model_date::serialize")]
    pub valid_until: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub last_synced_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub ledger_synced_until: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub bank_transactions_email_cutoff_at: Option<Timestamp>,
    pub error_message: Option<String>,
    #[serde(serialize_with = "model_date::serialize")]
    pub rate_limited_until: Option<Timestamp>,
    #[default]
    pub consecutive_sync_failures: u8,
    /// When the connection stopped working, until it syncs again: kept by the hooks below.
    #[serde(serialize_with = "model_date::serialize")]
    pub broken_at: Option<Timestamp>,
    /// Read through [`BankingConnection::required_action_reason`], which also covers a lapsed
    /// consent the sync hasn't flagged yet.
    #[serde(skip)]
    pub action_required_reason: Option<BankingConnectionActionReason>,
    #[serde(skip)]
    pub pending_accounts_data: Option<Value>,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub deleted_at: Option<Timestamp>,
    #[serde(skip)]
    pub space_id: Option<Uuid>,

    #[belongs_to]
    pub user: BelongsTo<User>,
    #[belongs_to]
    pub space: BelongsTo<Option<Space>>,
    #[has_many(filter = Account::not_deleted())]
    pub accounts: HasMany<Account>,
    #[has_many]
    pub sync_logs: HasMany<BankingSyncLog>,
    #[has_one(latest_of_many)]
    pub latest_sync_log: HasOne<Option<BankingSyncLog>>,
}

impl Hooks for BankingConnection {
    async fn creating(draft: &mut Draft<Self>) -> laravel::Result<()> {
        match draft.get(Self::status).copied() {
            Some(status) if is_broken(status) => {
                if draft.get(Self::broken_at).copied().flatten().is_none() {
                    draft.set(Self::broken_at, Some(laravel::now().timestamp()));
                }
            }
            Some(BankingConnectionStatus::Active) => draft.set(Self::broken_at, None),
            _ => {}
        }

        concerns::fill_default_space(draft).await
    }

    /// `broken_at` is the clock the reconnect reminders run on: an Expired connection that turns
    /// Error (or back) keeps its first stamp, and so does a reconnect abandoned at the bank.
    async fn updating(&mut self, changes: &Changes<Self>) -> laravel::Result<()> {
        if !changes.has(Self::status) {
            return Ok(());
        }
        if is_broken(self.status) {
            self.broken_at.get_or_insert_with(|| laravel::now().timestamp());
        } else if self.is_active() {
            self.broken_at = None;
        }

        Ok(())
    }
}

/// Whether the status says the connection stopped working: its consent expired or its syncs fail.
fn is_broken(status: BankingConnectionStatus) -> bool {
    matches!(
        status,
        BankingConnectionStatus::Expired | BankingConnectionStatus::Error
    )
}

impl BelongsToSpace for BankingConnection {
    const USER_ID: laravel::model::Column<Self, Uuid> = Self::user_id;
    const SPACE_ID: laravel::model::Column<Self, Option<Uuid>> = Self::space_id;
}

/// The session a provider hands back once the user authorized the connection.
#[derive(Clone, Debug, Deserialize)]
pub struct ProviderSession {
    pub session_id: String,
    #[serde(default)]
    pub access: ProviderSessionAccess,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ProviderSessionAccess {
    #[serde(default, deserialize_with = "wall_clock")]
    pub valid_until: Option<Timestamp>,
}

/// A provider's date-time as its wall-clock time, without converting it to UTC or keeping the
/// fraction. A bare day is its midnight.
fn wall_clock<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<Timestamp>, D::Error> {
    use serde::de::Error;

    let Some(text) = Option::<String>::deserialize(deserializer)? else {
        return Ok(None);
    };
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }

    // The wall-clock time is the text's own date and time, whatever offset follows it.
    let written = text.get(..19).unwrap_or(text).replacen(' ', "T", 1);
    let civil = match written.parse::<laravel::time::civil::DateTime>() {
        Ok(civil) => civil,
        Err(_) => text
            .parse::<laravel::time::civil::Date>()
            .map_err(D::Error::custom)?
            .at(0, 0, 0, 0),
    };
    // This never fails: one of the two parses above already succeeded, so whatever follows the
    // seconds is ignored.
    text.parse::<Timestamp>()
        .map(|_| ())
        .or_else(|_| written.parse::<laravel::time::civil::DateTime>().map(|_| ()))
        .or_else(|_| text.parse::<laravel::time::civil::Date>().map(|_| ()))
        .map_err(D::Error::custom)?;

    Ok(Some(crate::support::dates::utc(civil)))
}

/// How a connection identifies itself in a log line: which bank it is tells one connector
/// misbehaving apart from the provider as a whole.
#[derive(Serialize)]
pub struct LogContext<'a> {
    pub connection_id: Uuid,
    pub aspsp_name: &'a str,
    pub aspsp_country: &'a str,
}

impl fmt::Display for LogContext<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&json!(self).to_string())
    }
}

/// What tells whether a connection needs its owner. The pages that show it on every visit and the
/// reminders to reconnect read these columns alone, since loading the model decrypts the connection's
/// credentials and fails when they can't be.
#[derive(Clone, Debug, FromRow, Serialize)]
pub struct ConnectionHealth {
    pub id: Uuid,
    pub aspsp_name: String,
    pub provider: BankingProvider,
    pub status: BankingConnectionStatus,
    pub valid_until: Option<Timestamp>,
    pub consecutive_sync_failures: u8,
    pub action_required_reason: Option<BankingConnectionActionReason>,
    pub broken_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}

impl ConnectionHealth {
    /// The connections meeting `condition`, by bank name.
    pub fn of(condition: Condition) -> Builder {
        db::table("banking_connections")
            .select([
                "id",
                "aspsp_name",
                "provider",
                "status",
                "valid_until",
                "consecutive_sync_failures",
                "action_required_reason",
                "broken_at",
                "updated_at",
            ])
            .filter(condition)
            .order_by("aspsp_name")
    }

    #[must_use]
    pub fn is_expired(&self) -> bool {
        self.status == BankingConnectionStatus::Expired
            || self
                .valid_until
                .is_some_and(|valid_until| valid_until < laravel::now().timestamp())
    }

    /// Whether the connection stopped syncing until its owner reconnects it or updates its
    /// credentials. Must agree with [`BankingConnection::requiring_user_action`].
    #[must_use]
    pub fn requires_user_action(&self) -> bool {
        match self.status {
            BankingConnectionStatus::Expired => true,
            BankingConnectionStatus::Error => {
                self.consecutive_sync_failures >= MAX_SCHEDULED_RETRIES
                    || self.consent_ran_out()
                    || self.action_required_reason.is_some_and(|reason| {
                        BankingConnectionActionReason::STAYING_IN_SCHEDULED_ROTATION.contains(&reason)
                    })
            }
            BankingConnectionStatus::Active => self.consent_ran_out(),
            BankingConnectionStatus::Pending => {
                self.broken_at.is_some()
                    && self
                        .updated_at
                        .is_some_and(|updated_at| updated_at <= reconnect_abandoned_before())
            }
            BankingConnectionStatus::AwaitingMapping | BankingConnectionStatus::Revoked => false,
        }
    }

    /// Why the connection needs its owner, or `None` when it doesn't:
    /// what the sync recorded, or what the state implies for one that broke before it did.
    #[must_use]
    pub fn required_action_reason(&self) -> Option<BankingConnectionActionReason> {
        if !self.requires_user_action() {
            return None;
        }

        Some(self.action_required_reason.unwrap_or_else(|| {
            if self.status != BankingConnectionStatus::Error || self.consent_ran_out() {
                BankingConnectionActionReason::ConsentExpired
            } else if self.consecutive_sync_failures > MAX_SCHEDULED_RETRIES {
                // An auth failure parks the connection one past the budget.
                BankingConnectionActionReason::AuthFailed
            } else {
                BankingConnectionActionReason::SyncKeepsFailing
            }
        }))
    }

    /// An Enable Banking consent at or past its `valid_until`.
    fn consent_ran_out(&self) -> bool {
        self.provider == BankingProvider::EnableBanking
            && self
                .valid_until
                .is_some_and(|valid_until| valid_until <= laravel::now().timestamp())
    }
}

impl SoftDeletes for BankingConnection {
    const DELETED_AT: laravel::model::Column<Self, Option<Timestamp>> = Self::deleted_at;
}

impl BankingConnection {
    /// Connections whose owner still exists: a soft-deleted user doesn't count.
    #[must_use]
    pub fn owner_exists() -> Condition {
        Self::user_id.is_in(db::table("users").select(["id"]).filter(col("deleted_at").is_null()))
    }

    /// Connections a scheduled sync picks up: those in a [syncable state](Self::syncable_state) outside
    /// a rate-limit backoff.
    #[must_use]
    pub fn eligible_for_scheduled_sync() -> Condition {
        let now = laravel::now().timestamp();

        Self::syncable_state() & (Self::rate_limited_until.is_null() | Self::rate_limited_until.le(now))
    }

    /// Active connections and Error ones still inside their retry budget, with an unexpired consent,
    /// plus Active Enable Banking ones whose consent ran out (the sync marks those expired), all with
    /// an owner. One the user's visit starts may reach them in a rate-limit backoff too
    /// ([`BankingProvider::meters_background_access`]).
    #[must_use]
    pub fn syncable_state() -> Condition {
        Self::owner_exists() & (Self::retried_with_valid_consent() | Self::consent_expired_while_active())
    }

    /// Active connections, and Error ones still inside their retry budget, with an unexpired consent.
    #[must_use]
    pub fn retried_with_valid_consent() -> Condition {
        let retrying = Self::status.eq(BankingConnectionStatus::Active)
            | (Self::status.eq(BankingConnectionStatus::Error)
                & Self::consecutive_sync_failures.lt(MAX_SCHEDULED_RETRIES));

        retrying & (Self::valid_until.is_null() | Self::valid_until.gt(laravel::now().timestamp()))
    }

    /// Active Enable Banking connections whose consent has run out. They are still dispatched so
    /// the sync job can mark them expired and tell the user.
    #[must_use]
    pub fn consent_expired_while_active() -> Condition {
        Self::provider.eq(BankingProvider::EnableBanking)
            & Self::status.eq(BankingConnectionStatus::Active)
            & Self::valid_until.le(laravel::now().timestamp())
    }

    /// Connections that stopped syncing until the user acts, the query twin of
    /// [`ConnectionHealth::requires_user_action`]: expired ones (flagged, or an Enable Banking consent past its
    /// `valid_until` the sync hasn't flagged yet), errored ones out of their retry budget or carrying
    /// a reason that keeps them in the scheduled syncs, and broken ones whose reconnect was left
    /// halfway at the bank. A first connection is Pending too, but it never broke.
    #[must_use]
    pub fn requiring_user_action() -> Condition {
        Self::status.eq(BankingConnectionStatus::Expired)
            | (Self::status.eq(BankingConnectionStatus::Pending)
                & Self::broken_at.is_not_null()
                & Self::updated_at.le(reconnect_abandoned_before()))
            | (Self::provider.eq(BankingProvider::EnableBanking)
                & Self::status.is_in([BankingConnectionStatus::Active, BankingConnectionStatus::Error])
                & Self::valid_until.le(laravel::now().timestamp()))
            | (Self::status.eq(BankingConnectionStatus::Error)
                & (Self::consecutive_sync_failures.ge(MAX_SCHEDULED_RETRIES)
                    | Self::action_required_reason.is_in(BankingConnectionActionReason::STAYING_IN_SCHEDULED_ROTATION)))
    }

    /// Connections with no Active sibling for the same bank: the user hasn't already replaced a broken
    /// one by connecting the bank afresh.
    #[must_use]
    pub fn without_active_replacement() -> Condition {
        db::raw!(
            "NOT EXISTS (SELECT 1 FROM banking_connections AS replacement
              WHERE replacement.user_id = banking_connections.user_id
                AND replacement.aspsp_name = banking_connections.aspsp_name
                AND replacement.status = 'active' AND replacement.deleted_at IS NULL)"
        )
        .into()
    }

    /// Connections the reconnect reminders are about: broken until the user acts, not replaced by a
    /// fresh connection to the same bank, and owned by someone who reads their mail, which leaves out
    /// the shared demo and press accounts.
    #[must_use]
    pub fn awaiting_reconnect_reminder(accounts: &Accounts) -> Condition {
        Self::not_deleted()
            & Self::requiring_user_action()
            & Self::without_active_replacement()
            & Self::broken_at.is_not_null()
            & Self::user.exists_where(User::excluding_shared_accounts(accounts) & User::not_deleted())
    }

    /// Connections without a successful sync since `since`; never-synced ones included.
    #[must_use]
    pub fn not_synced_since(since: Timestamp) -> Condition {
        Self::last_synced_at.is_null() | Self::last_synced_at.lt(since)
    }

    #[must_use]
    pub fn log_context(&self) -> LogContext<'_> {
        LogContext {
            connection_id: self.id,
            aspsp_name: &self.aspsp_name,
            aspsp_country: &self.aspsp_country,
        }
    }

    /// Whether the bank is on our curated beta list.
    #[must_use]
    pub fn is_beta(&self) -> bool {
        self.provider.is_beta_bank(&self.aspsp_name, Some(&self.aspsp_country))
    }

    #[must_use]
    pub fn is_active(&self) -> bool {
        self.status == BankingConnectionStatus::Active
    }

    #[must_use]
    pub const fn uses_api_key(&self) -> bool {
        self.provider.uses_api_key()
    }

    /// Points the connection at a freshly authorized provider session, handing back the full
    /// retry budget: reconnecting is the way out of a parked connection.
    /// `state_token` is left as given: the callback that used it up clears it.
    ///
    /// # Errors
    ///
    /// Fails when the update fails.
    pub async fn activate_with_session(
        &mut self,
        session: &ProviderSession,
        state_token: Option<String>,
    ) -> laravel::Result<()> {
        db::transaction(async |_| {
            self.refresh_locked().await?;
            update!(self {
                session_id: &session.session_id,
                status: BankingConnectionStatus::Active,
                valid_until: session.access.valid_until,
                error_message: None::<String>,
                consecutive_sync_failures: 0,
                action_required_reason: None::<BankingConnectionActionReason>,
                state_token: state_token,
            })
            .await?;

            Ok(())
        })
        .await
    }

    /// Runs `map` on the row as it is now, locked, if it still awaits its mapping, and returns
    /// whether it did. A connection is mapped once: `map` must leave it in another status. Whatever it
    /// writes is undone if it fails. This copy becomes the row either way.
    ///
    /// # Errors
    ///
    /// Fails when the row can't be read, or as `map` does.
    pub async fn map_once(&mut self, map: impl AsyncFnOnce(&mut Self) -> laravel::Result<()>) -> laravel::Result<bool> {
        db::transaction(async |_| {
            self.refresh_locked().await?;
            if self.status != BankingConnectionStatus::AwaitingMapping {
                return Ok(false);
            }
            map(self).await?;

            Ok(true)
        })
        .await
    }

    /// Cleans up after an authorization the bank didn't complete, unless its state token was used up or
    /// replaced since this copy was loaded: another callback answered it, or the user started again.
    /// The token survives here, so a callback that completes it can still come.
    ///
    /// An Active connection is here only because the user backed out of an early renewal: its consent
    /// is untouched, so it keeps syncing. A failed reconnect fixed nothing: the connection goes back to
    /// needing its owner for the reason it did, or to Error when it had none. A brand new connection
    /// has nothing worth keeping.
    ///
    /// # Errors
    ///
    /// Fails when the connection can't be read or written.
    pub async fn abandon_authorization(&mut self, message: String) -> laravel::Result<()> {
        let state_token = self.state_token.clone();
        db::transaction(async |_| {
            self.refresh_locked().await?;
            if self.is_active() || self.state_token != state_token {
                return Ok(());
            }
            if self.accounts().exists().await? {
                update!(self {
                    status: self
                        .action_required_reason
                        .map_or(BankingConnectionStatus::Error, BankingConnectionActionReason::status),
                    error_message: Some(message),
                })
                .await?;
            } else {
                update!(self {
                    deleted_at: Some(laravel::now().timestamp())
                })
                .await?;
            }

            Ok(())
        })
        .await
    }

    /// Runs `write` on the row as it is now, locked, and returns what it did. Writes nothing and
    /// returns `None` when the connection was deleted, or given another session or other credentials,
    /// since this copy was loaded: what a sync found out through the old ones no longer applies.
    /// This copy becomes the row as `write` left it.
    ///
    /// # Errors
    ///
    /// Fails when the row can't be read, or as `write` does.
    pub async fn unless_superseded<T>(
        &mut self,
        write: impl AsyncFnOnce(&mut Self) -> laravel::Result<T>,
    ) -> laravel::Result<Option<T>> {
        let loaded = &*self;
        let written = db::transaction(async |_| {
            let Some(mut current) = loaded.locked().await?.filter(|current| loaded.is_current(current)) else {
                return Ok(None);
            };
            let written = write(&mut current).await?;

            Ok(Some((current, written)))
        })
        .await?;

        Ok(written.map(|(current, written)| {
            *self = current;
            written
        }))
    }

    /// Whether the connection was deleted, or given another session or other credentials, since this
    /// copy was loaded.
    ///
    /// # Errors
    ///
    /// Fails when the row can't be read.
    pub async fn is_superseded(&self) -> laravel::Result<bool> {
        Ok(!self.fresh().await?.is_some_and(|current| self.is_current(&current)))
    }

    /// Reads the row again, locked until the transaction ends. An update only writes what differs from
    /// the copy it is made on, so one on a copy a sync has written over since would leave that in place.
    ///
    /// # Errors
    ///
    /// Fails when the row can't be read.
    pub async fn refresh_locked(&mut self) -> laravel::Result<()> {
        if let Some(current) = self.locked().await? {
            *self = current;
        }

        Ok(())
    }

    /// The status a failed sync leaves: Error, unless the user is at the bank reconnecting.
    #[must_use]
    pub fn failing_status(&self) -> BankingConnectionStatus {
        match self.status {
            BankingConnectionStatus::Pending => BankingConnectionStatus::Pending,
            _ => BankingConnectionStatus::Error,
        }
    }

    async fn locked(&self) -> laravel::Result<Option<Self>> {
        Self::query()
            .filter(Self::id.eq(self.id))
            .lock_for_update()
            .first()
            .await
    }

    fn is_current(&self, current: &Self) -> bool {
        current.deleted_at.is_none()
            && self.session_id == current.session_id
            && self.api_token == current.api_token
            && self.api_secret == current.api_secret
    }

    #[must_use]
    pub fn has_pending_accounts(&self) -> bool {
        self.pending_accounts_data.as_ref().is_some_and(|data| match data {
            Value::Null => false,
            Value::Array(accounts) => !accounts.is_empty(),
            Value::Object(accounts) => !accounts.is_empty(),
            _ => true,
        })
    }

    /// Pending accounts the user can actually map: providers sometimes report accounts without a
    /// `uid`, which can never be synced.
    #[must_use]
    pub fn mappable_pending_accounts(&self) -> Vec<&Value> {
        self.pending_accounts()
            .filter(|account| is_truthy(&account["uid"]))
            .collect()
    }

    /// Names of the pending accounts left out of the mapping screen, so the user is told why an
    /// account they see at their bank never shows up there.
    #[must_use]
    pub fn unmappable_pending_account_names(&self) -> Vec<String> {
        let fallback = crate::locale::translate("Bank Account");

        self.pending_accounts()
            .filter(|account| !is_truthy(&account["uid"]))
            .map(|account| crate::services::banking::account_name::format(account, &fallback))
            .collect()
    }

    /// Whether a pending account is something other than an object or a list.
    /// [`BankingConnection::mappable_pending_accounts`] drops one silently, so the mapping screen
    /// checks this first and fails.
    #[must_use]
    pub fn has_malformed_pending_accounts(&self) -> bool {
        self.pending_accounts()
            .any(|account| !matches!(account, Value::Object(_) | Value::Array(_)))
    }

    /// The pending accounts: a list's items, or an object's values.
    pub fn pending_accounts(&self) -> impl Iterator<Item = &Value> {
        let data = self.pending_accounts_data.as_ref();
        let listed = data.and_then(Value::as_array).into_iter().flatten();
        let keyed = data
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(serde_json::Map::values);

        listed.chain(keyed)
    }

    #[must_use]
    pub fn is_expired(&self) -> bool {
        self.health().is_expired()
    }

    #[must_use]
    pub fn requires_user_action(&self) -> bool {
        self.health().requires_user_action()
    }

    #[must_use]
    pub fn required_action_reason(&self) -> Option<BankingConnectionActionReason> {
        self.health().required_action_reason()
    }

    #[must_use]
    pub fn health(&self) -> ConnectionHealth {
        ConnectionHealth {
            id: self.id,
            aspsp_name: self.aspsp_name.clone(),
            provider: self.provider,
            status: self.status,
            valid_until: self.valid_until,
            consecutive_sync_failures: self.consecutive_sync_failures,
            action_required_reason: self.action_required_reason,
            broken_at: self.broken_at,
            updated_at: self.updated_at,
        }
    }

    /// What the user does to bring this connection back when it needs them.
    #[must_use]
    pub const fn user_action(&self) -> BankingConnectionUserAction {
        self.provider.user_action()
    }

    /// Where the owner starts the consent at the bank again: `route('open-banking.reconnect')`.
    #[must_use]
    pub fn reconnect_url(id: Uuid) -> String {
        laravel::url::to(&format!("/open-banking/connections/{id}/reconnect"))
    }

    /// Whether the consent is close enough to running out that the user should renew it now.
    #[must_use]
    pub fn is_expiring_soon(&self) -> bool {
        let warning_starts = laravel::now()
            .checked_add(EXPIRY_WARNING_DAYS.days())
            .expect("a week from now is a time")
            .timestamp();

        self.valid_until
            .is_some_and(|valid_until| !self.is_expired() && valid_until < warning_starts)
    }

    /// Whether the owner's paid plan leaves this connection out right now: an owner who paused
    /// their plan, or a bank through the
    /// aggregator owned by someone paying the latam price. Neither synced nor reconnected; it syncs again once the pause ends.
    ///
    /// # Errors
    ///
    /// Fails when the owner's subscription can't be read.
    pub async fn is_off_owners_plan(&self, owner: &User) -> laravel::Result<bool> {
        Self::is_provider_off_plan(self.provider, owner).await
    }

    /// [`BankingConnection::is_off_owners_plan`] without loading the model, which decrypts its
    /// credentials.
    ///
    /// # Errors
    ///
    /// Fails when the owner's subscription can't be read.
    pub async fn is_provider_off_plan(provider: BankingProvider, owner: &User) -> laravel::Result<bool> {
        Ok(owner.has_paused_subscription().await?
            || (provider.plan_feature() == PlanFeature::BankAggregator && owner.pays_latam_price().await?))
    }

    #[must_use]
    pub fn is_rate_limited(&self) -> bool {
        self.rate_limited_until
            .is_some_and(|until| until > laravel::now().timestamp())
    }
}

/// A reconnect started before this and still Pending was left at the bank.
fn reconnect_abandoned_before() -> Timestamp {
    laravel::now().timestamp() - ABANDONED_RECONNECT_GRACE_MINUTES.minutes()
}

/// Whether a decoded JSON value counts as filled in: `0`, `"0"` and empty values don't.
fn is_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64() != Some(0.0),
        Value::String(text) => !text.is_empty() && text != "0",
        Value::Array(items) => !items.is_empty(),
        Value::Object(entries) => !entries.is_empty(),
    }
}

/// An active Enable Banking connection.
#[factory(BankingConnection)]
pub struct BankingConnectionFactory;

const COUNTRIES: [&str; 5] = ["ES", "DE", "FR", "IT", "NL"];

impl BankingConnectionFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<BankingConnection> {
        create!(BankingConnection {
            user: User::factory(),
            provider: BankingProvider::EnableBanking,
            authorization_id: fake.uuid().to_string(),
            session_id: fake.uuid().to_string(),
            aspsp_name: fake.company(),
            aspsp_country: *fake.pick(&COUNTRIES),
            status: BankingConnectionStatus::Active,
            valid_until: in_days(90),
            last_synced_at: laravel::now().timestamp(),
        })
    }

    #[must_use]
    pub fn pending(self) -> Self {
        self.state(|connection, _| {
            connection
                .status(BankingConnectionStatus::Pending)
                .session_id(None::<String>)
                .last_synced_at(None::<Timestamp>)
        })
    }

    #[must_use]
    pub fn expired(self) -> Self {
        self.state(|connection, _| {
            connection
                .status(BankingConnectionStatus::Expired)
                .action_required_reason(BankingConnectionActionReason::ConsentExpired)
                .valid_until(in_days(-1))
        })
    }

    /// A connection that stopped syncing until its owner acts, as
    /// [`crate::actions::open_banking::require_user_action`] leaves it.
    #[must_use]
    pub fn requiring_user_action(self, reason: BankingConnectionActionReason) -> Self {
        self.state(move |connection, _| {
            connection
                .status(reason.status())
                .action_required_reason(reason)
                .consecutive_sync_failures(match reason {
                    BankingConnectionActionReason::BankKeepsRejecting => 0,
                    BankingConnectionActionReason::AuthFailed => MAX_SCHEDULED_RETRIES + 1,
                    _ => MAX_SCHEDULED_RETRIES,
                })
        })
    }

    #[must_use]
    pub fn revoked(self) -> Self {
        self.state(|connection, _| connection.status(BankingConnectionStatus::Revoked))
    }

    #[must_use]
    pub fn awaiting_mapping(self) -> Self {
        self.state(|connection, fake| {
            connection
                .status(BankingConnectionStatus::AwaitingMapping)
                .last_synced_at(None::<Timestamp>)
                .pending_accounts_data(json!([{
                    "uid": fake.uuid(),
                    "currency": "EUR",
                    "name": "Test Account",
                    "account_id": { "iban": "ES1234567890123456789012" },
                }]))
        })
    }

    #[must_use]
    pub fn error(self) -> Self {
        self.state(|connection, _| {
            connection
                .status(BankingConnectionStatus::Error)
                .error_message("Connection failed: bank returned an error")
                .consecutive_sync_failures(1)
        })
    }

    /// A connection the provider rate limited: still Active, backing off, and carrying an error
    /// message instead of a sync.
    #[must_use]
    pub fn rate_limited(self) -> Self {
        self.state(|connection, _| {
            connection
                .status(BankingConnectionStatus::Active)
                .last_synced_at(None::<Timestamp>)
                .rate_limited_until(laravel::now().timestamp() + 1.hour())
                .error_message("Rate limit exceeded. Please wait a few minutes and try again.")
        })
    }

    /// A connection through an API-key provider, with that provider's credentials, bank name,
    /// country and logo.
    #[must_use]
    pub fn api_key_provider(self, provider: BankingProvider) -> Self {
        self.state(move |connection, fake| {
            let (token, secret, name, country, logo) = api_key_credentials(provider, fake);

            connection
                .provider(provider)
                .authorization_id(None::<String>)
                .session_id(None::<String>)
                .api_token(token)
                .api_secret(secret)
                .aspsp_name(name)
                .aspsp_country(country)
                .aspsp_logo(logo)
                .valid_until(None::<Timestamp>)
        })
    }
}

/// The credentials, bank name, country and logo of an API-key provider's factory state.
fn api_key_credentials(
    provider: BankingProvider,
    fake: &mut Faker,
) -> (String, Option<String>, &'static str, &'static str, &'static str) {
    let uuid = fake.uuid();
    match provider {
        BankingProvider::IndexaCapital => (
            format!("test-indexa-token-{uuid}"),
            None,
            "Indexa Capital",
            "ES",
            "/images/banks/logos/indexa-capital.jpg",
        ),
        BankingProvider::Binance => (
            format!("test-binance-api-key-{uuid}"),
            Some(format!("test-binance-api-secret-{}", fake.uuid())),
            "Binance",
            "ES",
            "https://whisper.money/storage/banks/logos/t1h5rqi19dJTPl6ZadziPjNwm0lrcdTFBRzB3iCy.png",
        ),
        BankingProvider::Bitpanda => (
            format!("test-bitpanda-api-key-{uuid}"),
            None,
            "Bitpanda",
            "ES",
            "https://whisper.money/storage/banks/logos/7Y6gl0gaFH1mStJMcUQ9VpgzX1kduyumm0dDhGlf.png",
        ),
        BankingProvider::Kraken => (
            format!("test-kraken-api-key-{uuid}"),
            // Kraken's secret is base64: alphanumerics in a length divisible by 4 decode as such.
            Some(fake.alphanumeric(64)),
            "Kraken",
            "ES",
            "/images/banks/logos/kraken.png",
        ),
        BankingProvider::Coinbase => (
            format!("organizations/org-{uuid}/apiKeys/key-{}", fake.uuid()),
            Some("-----BEGIN EC PRIVATE KEY-----\nFAKEKEY\n-----END EC PRIVATE KEY-----".to_owned()),
            "Coinbase",
            "ES",
            "https://whisper.money/storage/banks/logos/coinbase.png",
        ),
        BankingProvider::InteractiveBrokers => (
            format!("test-ib-token-{uuid}"),
            Some(fake.number(100_000_u32..=999_999).to_string()),
            "Interactive Brokers",
            "US",
            "/images/banks/logos/interactive-brokers.png",
        ),
        BankingProvider::Wise => (
            format!("test-wise-api-token-{uuid}"),
            None,
            "Wise",
            "BE",
            "https://whisper.money/storage/banks/logos/wise.png",
        ),
        BankingProvider::EnableBanking => unreachable!("Enable Banking authenticates without an API key"),
    }
}

fn in_days(days: i64) -> Timestamp {
    laravel::now()
        .checked_add(days.days())
        .expect("a few months from now is a time")
        .timestamp()
}

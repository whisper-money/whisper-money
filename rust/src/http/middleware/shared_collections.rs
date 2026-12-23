//! The props that list the user's own records on every page: `HandleInertiaRequests::userCollectionProps`.

use laravel::db::{self, FromRow, col};
use laravel::inertia::{self, Prop};
use laravel::str::Uuid;
use laravel::time::{SignedDuration, Timestamp};
use serde::Serialize;
use serde_json::Value;

use crate::enums::BankingProvider;
use crate::http::handlers::accounts;
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, AutomationRule, Bank, BankingConnection, Category, Label, User};
use crate::services::user_collection_versions::CollectionVersions;

/// Enough for the banner to name every bank in practice, bounded on every response.
const BANK_CONNECTION_ISSUES_LIMIT: u64 = 10;

/// The user's lists, each as the page receives it. A guest gets empty lists, so the frontend reads
/// them unconditionally.
pub struct SharedCollections {
    pub bank_connection_issues: Prop,
    pub banking_connections: Prop,
    pub accounts: Prop,
    pub categories: Prop,
    pub banks: Prop,
    pub automation_rules: Prop,
    pub labels: Prop,
}

impl SharedCollections {
    /// With `versions`, the five versioned lists are once props the client keeps between visits,
    /// keyed by the user and a fingerprint of the rows behind them: a write moves the fingerprint, so
    /// the next page carries a key the client doesn't hold and the list comes down again, while a
    /// visit that changed nothing skips the queries and the payload. The hour is a backstop for a
    /// write the fingerprint can't see. Without them, the lists are plain lazy props, always sent.
    ///
    /// The banking connections stay plain lazy props: they are small, and which of them have expired
    /// moves with the clock rather than with a write.
    pub fn of(user: Option<&User>, versions: Option<&CollectionVersions>) -> Self {
        let Some(user) = user else {
            let empty = || inertia::lazy(async || Vec::<Value>::new());
            return Self {
                bank_connection_issues: empty(),
                banking_connections: empty(),
                accounts: empty(),
                categories: empty(),
                banks: empty(),
                automation_rules: empty(),
                labels: empty(),
            };
        };

        let user_id = user.id;
        let versioned = |list: Prop, prop: &str, version: fn(&CollectionVersions) -> &str| match versions {
            Some(versions) => list
                .once_as(format!("{prop}:{user_id}:{}", version(versions)))
                .until(SignedDuration::from_hours(1)),
            None => list,
        };
        let issues_user = user.clone();

        Self {
            bank_connection_issues: inertia::lazy(async move || bank_connection_issues(&issues_user).await),
            banking_connections: inertia::lazy(async move || banking_connections(user_id).await),
            accounts: versioned(
                inertia::lazy(async move || listed_accounts(user_id).await),
                "accounts",
                |versions| &versions.accounts,
            ),
            categories: versioned(
                inertia::lazy(async move || listed_categories(user_id).await),
                "categories",
                |versions| &versions.categories,
            ),
            banks: versioned(
                inertia::lazy(async move || listed_banks(user_id).await),
                "banks",
                |versions| &versions.banks,
            ),
            automation_rules: versioned(
                inertia::lazy(async move || listed_automation_rules(user_id).await),
                "automationRules",
                |versions| &versions.automation_rules,
            ),
            labels: versioned(
                inertia::lazy(async move || listed_labels(user_id).await),
                "labels",
                |versions| &versions.labels,
            ),
        }
    }
}

/// A banking connection as the frontend's `bankingConnections` lists it.
///
/// Read from the table rather than as `BankingConnection` models, as the PHP app selects only
/// these columns: loading the model would decrypt every connection's credentials on every page.
#[derive(FromRow, Serialize)]
pub struct BankingConnectionSummary {
    pub id: Uuid,
    pub aspsp_name: String,
    pub provider: String,
    pub status: String,
}

/// Every banking connection of the user that isn't deleted, in the table's order.
async fn banking_connections(user_id: Uuid) -> laravel::Result<Vec<BankingConnectionSummary>> {
    db::table("banking_connections")
        .select(["id", "aspsp_name", "provider", "status"])
        .filter(col("user_id").eq(user_id) & col("deleted_at").is_null())
        .get()
        .await
}

#[derive(FromRow)]
struct ConnectionNeedingReconnect {
    id: Uuid,
    aspsp_name: String,
    provider: BankingProvider,
    status: String,
    valid_until: Option<Timestamp>,
}

#[derive(Serialize)]
struct BankConnectionIssue {
    id: Uuid,
    aspsp_name: String,
    provider: BankingProvider,
    reason: &'static str,
    reconnect_url: Option<String>,
}

/// The connections that stopped syncing until the user reconnects them, for the app-wide banner:
/// `bankConnectionIssuesFor`. An Enable Banking connection carries the URL that restarts its
/// consent at the bank; one through an API-key provider is fixed on the connections page.
///
/// Connections through a provider the user's plan doesn't include are left out: every provider
/// needs the plan, and the latam price leaves the Enable Banking ones out.
///
/// TODO(D2):
/// the reconnect URL is PHP's `open-banking.reconnect`, a route Rust doesn't serve yet.
async fn bank_connection_issues(user: &User) -> laravel::Result<Vec<BankConnectionIssue>> {
    if !user.has_pro_plan().await? {
        return Ok(Vec::new());
    }
    let mut shown = col("user_id").eq(user.id) & col("deleted_at").is_null() & BankingConnection::needing_reconnect();
    if user.pays_latam_price().await? {
        shown &= col("provider").ne(BankingProvider::EnableBanking);
    }

    let connections: Vec<ConnectionNeedingReconnect> = db::table("banking_connections")
        .select(["id", "aspsp_name", "provider", "status", "valid_until"])
        .filter(shown)
        .order_by(col("aspsp_name"))
        .limit(BANK_CONNECTION_ISSUES_LIMIT)
        .get()
        .await?;
    let now = laravel::now().timestamp();

    Ok(connections
        .into_iter()
        .map(|connection| {
            let expired = connection.status == "expired" || connection.valid_until.is_some_and(|until| until < now);

            BankConnectionIssue {
                id: connection.id,
                aspsp_name: connection.aspsp_name,
                provider: connection.provider,
                reason: if expired { "expired" } else { "error" },
                reconnect_url: (connection.provider == BankingProvider::EnableBanking)
                    .then(|| laravel::url::to(&format!("/open-banking/connections/{}/reconnect", connection.id))),
            }
        })
        .collect())
}

/// Every account, archived ones included, by name, with its bank; the property's detail is only
/// loaded for the appended `linked_loan_account_id`, and hidden.
async fn listed_accounts(user_id: Uuid) -> laravel::Result<Vec<Value>> {
    let accounts = Account::query()
        .filter(Account::user_id.eq(user_id) & Account::not_deleted())
        .with((Account::bank, Account::real_estate_detail))
        .order_by(Account::name)
        .get()
        .await?;

    accounts.iter().map(accounts::listed).collect()
}

/// `$user->categories()->forDisplay()`.
pub(crate) async fn listed_categories(user_id: Uuid) -> laravel::Result<Vec<Category>> {
    Category::query()
        .filter(Category::user_id.eq(user_id) & Category::not_deleted())
        .order_by(Category::name)
        .get()
        .await
}

/// `$user->banks()` is a has-many (`banks.user_id = ?`) before its `whereNull('user_id')` group,
/// so it holds the user's own banks only, unlike the public-or-own `Bank::available_for`.
pub(crate) async fn listed_banks(user_id: Uuid) -> laravel::Result<Vec<Bank>> {
    Bank::query()
        .filter(Bank::user_id.eq(user_id) & Bank::not_deleted())
        .order_by(Bank::name)
        .get()
        .await
}

pub(crate) async fn listed_automation_rules(user_id: Uuid) -> laravel::Result<Vec<AutomationRule>> {
    AutomationRule::query()
        .filter(AutomationRule::user_id.eq(user_id) & AutomationRule::not_deleted())
        .with((AutomationRule::category, AutomationRule::labels))
        .order_by(AutomationRule::priority)
        .get()
        .await
}

pub(crate) async fn listed_labels(user_id: Uuid) -> laravel::Result<Vec<Label>> {
    Label::query()
        .filter(Label::user_id.eq(user_id) & Label::not_deleted())
        .order_by(Label::name)
        .get()
        .await
}

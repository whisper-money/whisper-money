//! `ConnectionAccountController`: which of a connection's accounts sync, once it is set up. A bank
//! account can start syncing into a new account or one the user had, and an account can stop
//! syncing and stay as a manual one.

use std::collections::HashSet;

use laravel::inertia::{self, props};
use laravel::model::update;
use laravel::prelude::*;
use serde_json::{Map, Value, json};

use super::{authorized_request, existing_account, owned, unconnected_accounts, users_account};
use crate::actions::open_banking::{SyncedAccount, create_synced_account, link_account, public_bank};
use crate::enums::{BankingProvider, BankingSyncTrigger};
use crate::http::redirects::back;
use crate::jobs::banking::SyncBankingConnectionJob;
use crate::locale::translate;
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, BankingConnection, User};
use crate::rules::{RawInput, trimmed_object};
use crate::services::banking::account_name;
use crate::services::banking::enable_banking::EnableBankingProvider;
use crate::support::loose_casts;

#[laravel::query]
pub struct ManageQuery {
    #[default]
    refresh: Option<String>,
}

/// The connection's synced accounts and the user's unconnected ones, and, on `?refresh`, the bank
/// accounts its consent covers that nothing syncs yet.
// @parity route:GET /open-banking/connections/{connection}/accounts
// @parity inertia:open-banking/manage-accounts
pub async fn index(
    Authenticated(user): Authenticated<User>,
    Query(query): Query<ManageQuery>,
    request: Request,
) -> laravel::Result<Response> {
    let connection: BankingConnection = request.model("connection").await?;
    owned(&user, &connection)?;

    let synced_accounts = Account::query()
        .filter(Account::banking_connection_id.eq(connection.id) & Account::not_deleted())
        .with(Account::bank)
        .get()
        .await?;
    let available_accounts = unconnected_accounts(&user).await?;
    let discovered_accounts = if query.refresh.as_deref().is_some_and(crate::rules::boolean_input) {
        Some(discover_accounts(&connection).await?)
    } else {
        None
    };

    Ok(inertia::render(
        "open-banking/manage-accounts",
        props! {
            connection => connection,
            syncedAccounts => synced_accounts,
            availableAccounts => available_accounts,
            discoveredAccounts => discovered_accounts,
        },
    )
    .into_response())
}

/// The bank accounts the consent covers that no connection of the user's syncs yet, each with the
/// details the session leaves out. A provider failure reads as none to offer.
async fn discover_accounts(connection: &BankingConnection) -> laravel::Result<Vec<Value>> {
    let Some(session_id) = session_id(connection) else {
        return Ok(Vec::new());
    };
    if connection.provider != BankingProvider::EnableBanking || !connection.is_active() {
        return Ok(Vec::new());
    }

    let provider = EnableBankingProvider::configured().await?;
    let session_uids = match session_uids(&provider, session_id).await {
        Ok(uids) => uids,
        Err(error) => {
            tracing::warn!(
                connection_id = %connection.id,
                error = %error,
                "Failed to refresh EnableBanking session accounts"
            );
            return Ok(Vec::new());
        }
    };

    let known_uids = Account::query()
        .filter(
            Account::user_id.eq(connection.user_id)
                & Account::banking_connection_id.is_not_null()
                & Account::not_deleted(),
        )
        .pluck(Account::external_account_id)
        .await?;
    let known_uids: HashSet<String> = known_uids.into_iter().flatten().collect();

    let mut discovered = Vec::new();
    for uid in session_uids {
        if known_uids.contains(&uid) {
            continue;
        }

        let Ok(details @ (Value::Object(_) | Value::Array(_))) = provider.account(&uid).await else {
            continue;
        };
        let Some(currency) = details.get("currency") else {
            return Err(laravel::Error::msg("Undefined array key \"currency\""));
        };
        discovered.push(json!({
            "uid": uid,
            "name": account_name::format(&details, &translate("Bank Account")),
            "currency": currency,
            "iban": details["account_id"]["iban"],
        }));
    }

    Ok(discovered)
}

/// The connection's session at the provider, if it has one.
fn session_id(connection: &BankingConnection) -> Option<&str> {
    connection
        .session_id
        .as_deref()
        .filter(|session| !session.is_empty() && *session != "0")
}

/// The uids of the accounts the session covers now, once each: `EnableBankingSessionAccounts::uids`.
/// It lists them in `accounts_data` when it has it, else in `accounts`, each one an account's `uid`
/// or the uid itself; entries without one are dropped. Repeats are
/// told as text, where PHP's `unique()` compares them loosely (`"1"` and `"01"` are one).
async fn session_uids(provider: &EnableBankingProvider, session_id: &str) -> laravel::Result<Vec<String>> {
    let session = provider.session(session_id).await?;
    if !session.is_object() && !session.is_array() {
        return Err(laravel::Error::msg("the session is not an array"));
    }
    let accounts = match session.get("accounts_data").filter(|accounts| !accounts.is_null()) {
        Some(accounts) => accounts,
        None => session
            .get("accounts")
            .ok_or_else(|| laravel::Error::msg("Undefined array key \"accounts\""))?,
    };
    let listed: Vec<&Value> = match accounts {
        Value::Null => Vec::new(),
        Value::Array(accounts) => accounts.iter().collect(),
        Value::Object(accounts) => accounts.values().collect(),
        scalar => vec![scalar],
    };

    let mut seen = HashSet::new();
    Ok(listed
        .into_iter()
        .filter_map(|account| match account {
            Value::Object(_) => account["uid"].as_str(),
            uid => uid.as_str(),
        })
        .filter(|uid| !uid.is_empty() && seen.insert(*uid))
        .map(ToOwned::to_owned)
        .collect())
}

/// `MapConnectionAccountRequest`.
struct MapAccount {
    bank_account_uid: String,
    link_to: Option<laravel::str::Uuid>,
    currency: Option<String>,
    name: Option<String>,
    iban: Option<String>,
}

/// Syncs one of the bank's accounts into a new account or one the user had. Whichever account
/// synced it before stops and stays as a manual one.
// @parity route:POST /open-banking/connections/{connection}/accounts/map
pub async fn map(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Redirect> {
    let connection: BankingConnection = request.model("connection").await?;
    authorized_request(&user, &connection)?;
    let input = validated_map(&user, &trimmed_object(request.parse()?)).await?;

    let current_holder = Account::query()
        .filter(
            Account::banking_connection_id.eq(connection.id)
                & Account::external_account_id.eq(&input.bank_account_uid)
                & Account::not_deleted(),
        )
        .first()
        .await?;
    if current_holder.is_none()
        && let Some(message) = refused_bank_account(&connection, &input.bank_account_uid).await?
    {
        let mut checks = RawInput::default();
        checks.reject("bank_account_uid", &translate(message));
        checks.validated(None::<()>)?;
    }

    let bank = public_bank(&connection).await?;
    let iban = match &current_holder {
        Some(holder) => holder.iban.clone(),
        None => input.iban.clone(),
    };

    let target = match input.link_to {
        Some(id) => {
            let target = users_account(&user, id)
                .await?
                .ok_or_else(|| laravel::abort_with(404, ""))?;
            if !target.r#type.can_sync_bank_transactions() {
                return Err(laravel::abort_with(422, ""));
            }
            Some(target)
        }
        None => None,
    };

    if let Some(mut holder) = current_holder
        && target.as_ref().is_none_or(|target| target.id != holder.id)
    {
        update!(holder {
            banking_connection_id: None::<laravel::str::Uuid>,
            external_account_id: None::<String>,
        })
        .await?;
    }

    match target {
        None => {
            let name = input
                .name
                .clone()
                .or_else(|| iban.clone())
                .unwrap_or_else(|| format!("{} Account", connection.aspsp_name));
            let synced = SyncedAccount {
                uid: Some(input.bank_account_uid.clone()),
                name,
                currency: input.currency.as_deref(),
                iban,
            };
            create_synced_account(&user, &connection, &bank, synced).await?;
        }
        Some(mut account) => {
            link_account(&user, &mut account, (&connection, &bank), &input.bank_account_uid, iban).await?;
        }
    }
    SyncBankingConnectionJob::queue_for(&connection, BankingSyncTrigger::AccountLinked).await?;

    Ok(back(&request).with(
        "success",
        translate("Account synced. Transactions will be updated shortly."),
    ))
}

/// Why a bank account the connection doesn't sync yet can't be added to it, if it can't: only the ones
/// its current session covers can.
async fn refused_bank_account(connection: &BankingConnection, uid: &str) -> laravel::Result<Option<&'static str>> {
    const NOT_COVERED: &str = "This bank account is not part of this connection.";

    let session_id = session_id(connection).filter(|_| connection.provider == BankingProvider::EnableBanking);
    let Some(session_id) = session_id else {
        return Ok(Some(NOT_COVERED));
    };
    if !connection.is_active() {
        return Ok(Some("Reconnect this bank to add accounts from it."));
    }

    let covered = async { session_uids(&EnableBankingProvider::configured().await?, session_id).await };
    match covered.await {
        Ok(uids) if uids.iter().any(|covered| covered == uid) => Ok(None),
        Ok(_) => Ok(Some(NOT_COVERED)),
        Err(error) => {
            tracing::warn!(
                connection_id = %connection.id,
                error = %error,
                "Failed to read EnableBanking session accounts while mapping"
            );
            Ok(Some(
                "We could not check this account with your bank right now. Please try again in a few minutes.",
            ))
        }
    }
}

/// `MapConnectionAccountRequest`: `bank_account_uid` `required|string|max:255`, `action`
/// `required|in:create,link`, `existing_account_id` `nullable|uuid|required_if:action,link` and one
/// of the user's accounts, trashed ones included, `currency` `nullable|string|size:3`, `name`
/// `nullable|string|max:255` and `iban` `nullable|string|max:34`.
// @parity form-request:App\Http\Requests\OpenBanking\MapConnectionAccountRequest
async fn validated_map(user: &User, input: &Map<String, Value>) -> laravel::Result<MapAccount> {
    let mut checks = RawInput::default();
    let uid = checks
        .required("bank_account_uid", input.get("bank_account_uid"))
        .and_then(|uid| checks.text("bank_account_uid", uid, 255));
    let action = checks
        .required("action", input.get("action"))
        .and_then(|action| checks.one_of("action", action, &["create", "link"]));

    let link_to = match input.get("existing_account_id") {
        None | Some(Value::Null) => {
            if input.get("action").and_then(loose_casts::string).as_deref() == Some("link") {
                checks.reject(
                    "existing_account_id",
                    "The existing account id field is required when action is link.",
                );
            }
            None
        }
        Some(value) => {
            existing_account(user, &mut checks, ("existing_account_id", "existing account id"), value).await?
        }
    };

    let currency = optional(&mut checks, input, "currency", |checks, value| {
        checks.sized_text("currency", Some(value), 3)
    });
    let name = optional(&mut checks, input, "name", |checks, value| {
        checks.text("name", value, 255)
    });
    let iban = optional(&mut checks, input, "iban", |checks, value| {
        checks.text("iban", value, 34)
    });

    let (uid, action) = checks.validated(uid.zip(action))?;

    Ok(MapAccount {
        bank_account_uid: uid.to_owned(),
        link_to: link_to.filter(|_| action == "link"),
        currency: currency.flatten(),
        name: name.flatten(),
        iban: iban.flatten(),
    })
}

/// A `nullable` field: `Some(None)` when it is missing or null, `Some(Some(text))` when it passes
/// the checks, `None` when it fails them.
fn optional<'a>(
    checks: &mut RawInput,
    input: &'a Map<String, Value>,
    field: &str,
    check: impl FnOnce(&mut RawInput, &'a Value) -> Option<&'a str>,
) -> Option<Option<String>> {
    match input.get(field) {
        None | Some(Value::Null) => Some(None),
        Some(value) => check(checks, value).map(|text| Some(text.to_owned())),
    }
}

/// Stops an account syncing; it stays, with its transactions, as a manual account.
// @parity route:POST /open-banking/connections/{connection}/accounts/{account}/unlink
pub async fn unlink(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Redirect> {
    let connection: BankingConnection = request.model("connection").await?;
    let mut account: Account = request.model("account").await?;
    owned(&user, &connection)?;
    if account.banking_connection_id != Some(connection.id) {
        return Err(laravel::abort_with(404, ""));
    }

    update!(account {
        banking_connection_id: None::<laravel::str::Uuid>,
        external_account_id: None::<String>,
    })
    .await?;

    Ok(back(&request).with(
        "success",
        translate("Account is no longer syncing. It is now a manual account."),
    ))
}

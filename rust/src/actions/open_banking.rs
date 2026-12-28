//! What the open-banking controllers and the sync job share: `RequireUserAction`,
//! `RepointSiblingConnections`, `DisconnectBankingConnection`, the `CreatesAccountsFromPending` and `HandlesSubscriptionGate`
//! concerns.

use std::collections::HashMap;

use laravel::db;
use laravel::mail;
use laravel::model::{create, update};
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::config::subscriptions::Subscriptions;
use crate::enums::{BankingConnectionActionReason, BankingConnectionStatus, BankingProvider, BankingSyncTrigger};
use crate::jobs::banking::SyncBankingConnectionJob;
use crate::locale::translate;
use crate::mail::banking::BankingConnectionActionRequiredEmail;
use crate::models::concerns::SoftDeletes;
use crate::models::{
    Account, AccountBalance, Bank, BankingConnection, MAX_SCHEDULED_RETRIES, ProviderSession, Transaction, User,
};
use crate::queue::EMAILS;
use crate::services::account_user_currency;
use crate::services::banking::enable_banking::EnableBankingProvider;
use crate::services::banking::{account_name, bank_logo};
use crate::support::loose_casts;

/// What a failed sync writes on its connection.
pub struct SyncFailure {
    pub message: String,
    pub consecutive_failures: u8,
}

/// The one way a connection comes to need its owner: whatever broke it, it ends in the same state
/// and the user hears about it the same way.
///
/// An errored connection also leaves the scheduled syncs, by spending what is left of its retry
/// budget, unless its reason keeps it in. The email goes out once per break: a connection already
/// waiting on the user keeps its reason current but is not emailed again until a successful sync or
/// a reconnect clears it.
///
/// Returns whether it was written: not when the connection was superseded since it was loaded
/// ([`BankingConnection::unless_superseded`]), and then nobody is emailed either.
///
/// # Errors
///
/// Fails when the connection can't be written or the mail queued.
pub async fn require_user_action(
    connection: &mut BankingConnection,
    owner: Option<&User>,
    reason: BankingConnectionActionReason,
    failure: Option<SyncFailure>,
) -> laravel::Result<bool> {
    let written = connection
        .unless_superseded(async |current| {
            let is_new_break = current.action_required_reason.is_none();
            let (error_message, failures) = match failure {
                Some(failure) => (Some(failure.message), failure.consecutive_failures),
                None => (current.error_message.clone(), current.consecutive_sync_failures),
            };
            let failures = if reason.status() == BankingConnectionStatus::Error && reason.leaves_scheduled_rotation() {
                failures.max(MAX_SCHEDULED_RETRIES)
            } else {
                failures
            };
            update!(current {
                status: match reason.status() {
                    BankingConnectionStatus::Error => current.failing_status(),
                    status => status,
                },
                error_message: error_message,
                consecutive_sync_failures: failures,
                action_required_reason: Some(reason),
            })
            .await?;

            Ok(is_new_break)
        })
        .await?;
    let Some(is_new_break) = written else {
        return Ok(false);
    };

    if !is_new_break {
        return Ok(true);
    }
    tracing::info!(
        context = %connection.log_context(),
        reason = json!(reason).as_str(),
        "Banking connection requires user action"
    );

    if let Some(user) = owner
        && user.can_receive_emails().await?
    {
        mail::to((user.email.as_str(), user.name.as_str()))
            .queue(BankingConnectionActionRequiredEmail {
                user: user.clone(),
                banking_connection: connection.clone(),
                reason,
            })
            .on_queue(EMAILS)
            .await?;
    }

    Ok(true)
}

/// Points the user's other connections to the same bank at a session that also covers their
/// accounts, and answers the session's account uids those siblings now hold.
///
/// Some banks keep one valid session per user: authorizing one connection revokes every other
/// connection's, and the new session lists all of the user's accounts there. A sibling is only
/// touched when every one of its accounts is matched by IBAN, never by position, so a bank whose
/// sessions don't collide never loses an account that was still syncing.
///
/// # Errors
///
/// Fails when the database or the queue can't be reached.
pub async fn repoint_sibling_connections(
    connection: &BankingConnection,
    session: &Value,
) -> laravel::Result<Vec<String>> {
    let uids_by_iban = uids_by_unique_iban(session["accounts"].as_array().map(Vec::as_slice).unwrap_or_default());
    if uids_by_iban.is_empty() {
        return Ok(Vec::new());
    }

    let siblings = BankingConnection::query()
        .filter(
            BankingConnection::user_id.eq(connection.user_id)
                & BankingConnection::provider.eq(BankingProvider::EnableBanking)
                & BankingConnection::aspsp_name.eq(&connection.aspsp_name)
                & BankingConnection::aspsp_country.eq(&connection.aspsp_country)
                & BankingConnection::id.ne(connection.id)
                & BankingConnection::not_deleted(),
        )
        .with(BankingConnection::accounts)
        .get()
        .await?;
    let provider_session: ProviderSession = serde_json::from_value(session.clone())?;

    let mut claimed = Vec::new();
    for mut sibling in siblings {
        let accounts = sibling.accounts.to_vec();
        let covered = !accounts.is_empty()
            && accounts.iter().all(|account| {
                account
                    .iban
                    .as_ref()
                    .is_some_and(|iban| uids_by_iban.contains_key(iban))
            });
        if !covered {
            continue;
        }

        db::transaction(async |_| {
            // The connection before its accounts, the order a sync that unlinks one locks them in.
            let state_token = sibling.state_token.clone();
            sibling.activate_with_session(&provider_session, state_token).await?;
            for account in &accounts {
                let uid = &uids_by_iban[account.iban.as_deref().unwrap_or_default()];
                Account::query()
                    .filter(Account::id.eq(account.id))
                    .update()
                    .external_account_id(Some(uid.clone()))
                    .await?;
                claimed.push(uid.clone());
            }

            Ok(())
        })
        .await?;

        SyncBankingConnectionJob::queue_for(&sibling, BankingSyncTrigger::Reconnect).await?;
    }

    Ok(claimed)
}

/// An IBAN the session lists twice (one per currency, say) can't tell its accounts apart, so it is
/// no evidence for either of them.
fn uids_by_unique_iban(accounts: &[Value]) -> HashMap<String, String> {
    let mut groups: HashMap<String, Vec<String>> = HashMap::new();
    for account in accounts {
        let (Some(uid), Some(iban)) = (
            filled_text(&account["uid"]),
            filled_text(&account["account_id"]["iban"]),
        ) else {
            continue;
        };
        groups.entry(iban).or_default().push(uid);
    }

    groups
        .into_iter()
        .filter_map(|(iban, uids)| match uids.as_slice() {
            [uid] => Some((iban, uid.clone())),
            _ => None,
        })
        .collect()
}

/// A value PHP's `filled()`-style truthiness keeps, as the string it casts to.
fn filled_text(value: &Value) -> Option<String> {
    loose_casts::bool(value).then(|| loose_casts::string(value)).flatten()
}

/// Creates every mappable pending account of the connection without asking, and activates it:
/// the type follows the provider, the bank is the public one of that name. Returns whether it did:
/// not when the connection isn't awaiting its mapping any more ([`BankingConnection::map_once`]).
///
/// # Errors
///
/// Fails when the database can't be written.
pub async fn create_accounts_from_pending(user: &User, connection: &mut BankingConnection) -> laravel::Result<bool> {
    connection
        .map_once(async |connection| {
            let bank = public_bank_with_logo(connection).await?;
            let fallback = format!("{} Account", connection.aspsp_name);

            for data in connection.mappable_pending_accounts() {
                let synced = SyncedAccount {
                    uid: loose_casts::string(&data["uid"]),
                    name: account_name::format(data, &fallback),
                    currency: data["currency"].as_str(),
                    iban: data["account_id"]["iban"].as_str().map(ToOwned::to_owned),
                };
                create_synced_account(user, connection, &bank, synced).await?;
            }

            update!(connection {
                status: BankingConnectionStatus::Active,
                pending_accounts_data: None::<Value>,
            })
            .await?;

            Ok(())
        })
        .await
}

/// A bank account a connection starts syncing into a new account.
pub struct SyncedAccount<'a> {
    pub uid: Option<String>,
    pub name: String,
    /// The currency the bank reported, which the user's stands in for when it is none.
    pub currency: Option<&'a str>,
    pub iban: Option<String>,
}

/// Creates the account a connection syncs a bank account into, of the provider's type and at the
/// public bank, and lets it set the user's currency when it is their first.
///
/// # Errors
///
/// Fails when the database can't be written.
pub async fn create_synced_account(
    user: &User,
    connection: &BankingConnection,
    bank: &Bank,
    synced: SyncedAccount<'_>,
) -> laravel::Result<Account> {
    let currency = account_user_currency::resolve_imported_currency(synced.currency, user).await?;
    let account = create!(Account {
        user_id: user.id,
        name: synced.name,
        bank_id: Some(bank.id),
        currency_code: currency,
        r#type: connection.provider.default_account_type(),
        banking_connection_id: Some(connection.id),
        external_account_id: synced.uid,
        iban: synced.iban,
    })
    .await?;
    account_user_currency::sync_from_first_account(user, &account).await?;

    Ok(account)
}

/// Points one of the user's accounts at the connection that now syncs `uid` into it, at the public
/// bank, keeping the IBAN it had when none is given, and lets it set the user's currency when it is
/// their first.
///
/// # Errors
///
/// Fails when the database can't be written.
pub async fn link_account(
    user: &User,
    account: &mut Account,
    (connection, bank): (&BankingConnection, &Bank),
    uid: &str,
    iban: Option<String>,
) -> laravel::Result<()> {
    let iban = iban.or_else(|| account.iban.clone());
    update!(account {
        banking_connection_id: Some(connection.id),
        external_account_id: Some(uid.to_owned()),
        iban: iban,
        bank_id: Some(bank.id),
        linked_at: Some(laravel::now().timestamp()),
    })
    .await?;

    account_user_currency::sync_from_first_account(user, account).await
}

/// The public bank of the connection's name, created with the connection's logo, if it is one we
/// keep, when there is none: `Bank::firstOrCreate`.
///
/// # Errors
///
/// Fails when the database can't be written.
pub async fn public_bank(connection: &BankingConnection) -> laravel::Result<Bank> {
    let logo = bank_logo::accepted(connection.aspsp_logo.as_deref()).await?;

    public_bank_named(&connection.aspsp_name, logo).await
}

/// The public bank of that name, created with `logo` when there is none: `Bank::firstOrCreate`.
///
/// # Errors
///
/// Fails when the database can't be written.
pub async fn public_bank_named(name: &str, logo: Option<String>) -> laravel::Result<Bank> {
    let existing = Bank::query()
        .filter(Bank::name.eq(name) & Bank::user_id.is_null() & Bank::not_deleted())
        .first()
        .await?;

    match existing {
        Some(bank) => Ok(bank),
        None => create!(Bank { name: name, logo: logo }).await,
    }
}

/// [`public_bank`], given the connection's logo when it has none yet: `sharedBankFor()`.
///
/// # Errors
///
/// Fails when the database can't be written.
pub async fn public_bank_with_logo(connection: &BankingConnection) -> laravel::Result<Bank> {
    let mut bank = public_bank(connection).await?;
    if bank.logo.as_deref().is_none_or(str::is_empty)
        && let Some(logo) = bank_logo::accepted(connection.aspsp_logo.as_deref()).await?
    {
        update!(bank { logo: Some(logo) }).await?;
    }

    Ok(bank)
}

/// Disconnects a connection: revokes its Enable Banking session when nothing else syncs through
/// it, deletes its accounts or leaves them behind as manual ones, and soft-deletes it as Revoked.
///
/// A failed revocation is only logged: the user asked to be disconnected, and the consent lapses
/// at the bank on its own.
///
/// # Errors
///
/// Fails when the database can't be written.
pub async fn disconnect_banking_connection(
    connection: &mut BankingConnection,
    delete_accounts: bool,
) -> laravel::Result<()> {
    let revoked_session = match connection.session_id.clone().filter(|_| revokes_session(connection)) {
        Some(session_id) if !session_is_shared(connection, &session_id).await? => Some(session_id),
        _ => None,
    };

    if delete_accounts {
        let now = laravel::now().timestamp();
        for account in connection.accounts().get().await? {
            Transaction::query()
                .filter(Transaction::account_id.eq(account.id) & Transaction::not_deleted())
                .update()
                .deleted_at(now)
                .await?;
            AccountBalance::query()
                .filter(AccountBalance::account_id.eq(account.id))
                .delete()
                .await?;
            Account::query()
                .filter(Account::id.eq(account.id))
                .update()
                .deleted_at(now)
                .await?;
        }
    } else {
        Account::query()
            .filter(Account::banking_connection_id.eq(connection.id) & Account::not_deleted())
            .update()
            .banking_connection_id(None::<laravel::str::Uuid>)
            .external_account_id(None::<String>)
            .await?;
    }

    update!(connection {
        status: BankingConnectionStatus::Revoked,
        deleted_at: laravel::now().timestamp(),
    })
    .await?;

    // Last: a sync still running would take the closed session for an expired one and email the user.
    if let Some(session_id) = revoked_session {
        revoke_session_quietly(connection, &session_id).await;
    }

    Ok(())
}

/// Revokes the session at Enable Banking, only logging a failure.
async fn revoke_session_quietly(connection: &BankingConnection, session_id: &str) {
    let revoked = match EnableBankingProvider::configured().await {
        Ok(provider) => provider
            .revoke_session(session_id)
            .await
            .map_err(|error| error.to_string()),
        Err(error) => Err(error.to_string()),
    };
    if let Err(error) = revoked {
        tracing::warn!(
            connection_id = %connection.id,
            session_id = %session_id,
            error = %error,
            "Failed to revoke EnableBanking session"
        );
    }
}

/// Only a live Enable Banking session has a consent to revoke.
fn revokes_session(connection: &BankingConnection) -> bool {
    connection.provider == BankingProvider::EnableBanking
        && connection.is_active()
        && connection
            .session_id
            .as_deref()
            .is_some_and(|session| !session.is_empty() && session != "0")
}

/// Whether another of the user's connections still syncs through the session: banks that keep one
/// session per user have every connection to them share it, so revoking it would take them all down.
async fn session_is_shared(connection: &BankingConnection, session_id: &str) -> laravel::Result<bool> {
    BankingConnection::query()
        .filter(
            BankingConnection::user_id.eq(connection.user_id)
                & BankingConnection::session_id.eq(session_id)
                & BankingConnection::id.ne(connection.id)
                & BankingConnection::not_deleted(),
        )
        .exists()
        .await
}

/// Whether the user's plan leaves the provider out. A connection costs us money with the provider
/// from the moment it is authorized, so it is never opened without a plan, onboarding included.
///
/// # Errors
///
/// Fails when the subscription can't be read.
pub async fn blocks_open_banking(user: &User, provider: BankingProvider) -> laravel::Result<bool> {
    if !Subscriptions::current().await?.enabled {
        return Ok(false);
    }

    Ok(!user.can_use_feature(provider.plan_feature()).await?)
}

/// The `402` a refused JSON request gets, pointing at where the plan can be had.
///
/// # Errors
///
/// Fails when the subscription can't be read.
pub async fn subscribe_json(user: &User) -> laravel::Result<Response> {
    Ok((
        StatusCode::PAYMENT_REQUIRED,
        Json(json!({ "redirect": plan_gate_url(user).await? })),
    )
        .into_response())
}

/// The redirect a refused page visit gets. A subscriber (a latam one reaching for a bank) is told
/// why, since billing is not where they expected to land.
///
/// # Errors
///
/// Fails when the subscription can't be read.
pub async fn subscribe_redirect(user: &User) -> laravel::Result<Response> {
    let redirect = Redirect::to(plan_gate_url(user).await?);

    Ok(if user.has_pro_plan().await? {
        redirect
            .with(
                "error",
                translate("Bank connections are available on the standard plan."),
            )
            .into_response()
    } else {
        redirect.into_response()
    })
}

/// Someone already paying changes plan from billing: the paywall sends every subscriber away.
async fn plan_gate_url(user: &User) -> laravel::Result<String> {
    crate::http::app_url(if user.has_pro_plan().await? {
        "/settings/billing"
    } else {
        "/subscribe"
    })
    .await
}

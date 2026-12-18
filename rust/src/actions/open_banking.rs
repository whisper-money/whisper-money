//! What the open-banking controllers share: `RepointSiblingConnections`, the
//! `CreatesAccountsFromPending` and `HandlesSubscriptionGate` concerns.

use std::collections::HashMap;

use laravel::db;
use laravel::model::{create, update};
use laravel::prelude::*;
use serde_json::{Value, json};

use crate::config::subscriptions::Subscriptions;
use crate::enums::{BankingConnectionStatus, BankingProvider, BankingSyncTrigger};
use crate::jobs::banking::SyncBankingConnectionJob;
use crate::locale::translate;
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, Bank, BankingConnection, ProviderSession, User};
use crate::services::account_user_currency;
use crate::services::banking::account_name;
use crate::support::php_value;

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
            for account in &accounts {
                let uid = &uids_by_iban[account.iban.as_deref().unwrap_or_default()];
                Account::query()
                    .filter(Account::id.eq(account.id))
                    .update()
                    .external_account_id(Some(uid.clone()))
                    .await?;
                claimed.push(uid.clone());
            }
            sibling.activate_with_session(&provider_session).await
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
    php_value::bool(value).then(|| php_value::string(value)).flatten()
}

/// Creates every mappable pending account of the connection without asking, and activates it:
/// the type follows the provider, the bank is the public one of that name.
///
/// # Errors
///
/// Fails when the database can't be written.
pub async fn create_accounts_from_pending(user: &User, connection: &mut BankingConnection) -> laravel::Result<()> {
    let bank = public_bank(connection).await?;
    let account_type = connection.provider.default_account_type();
    let fallback = format!("{} Account", connection.aspsp_name);

    let pending: Vec<Value> = connection.mappable_pending_accounts().into_iter().cloned().collect();
    for data in &pending {
        let currency = account_user_currency::resolve_imported_currency(data["currency"].as_str(), user).await?;
        let account = create!(Account {
            user_id: user.id,
            name: account_name::format(data, &fallback),
            bank_id: Some(bank.id),
            currency_code: currency,
            r#type: account_type,
            banking_connection_id: Some(connection.id),
            external_account_id: php_value::string(&data["uid"]),
            iban: data["account_id"]["iban"].as_str().map(ToOwned::to_owned),
        })
        .await?;
        account_user_currency::sync_from_first_account(user, &account).await?;
    }

    update!(connection {
        status: BankingConnectionStatus::Active,
        pending_accounts_data: None::<Value>,
    })
    .await?;

    Ok(())
}

/// The public bank of the connection's name, created with its logo when there is none
/// (`Bank::firstOrCreate`), and given the logo it lacks.
async fn public_bank(connection: &BankingConnection) -> laravel::Result<Bank> {
    let existing = Bank::query()
        .filter(Bank::name.eq(&connection.aspsp_name) & Bank::user_id.is_null() & Bank::not_deleted())
        .first()
        .await?;
    let Some(mut bank) = existing else {
        return create!(Bank {
            name: &connection.aspsp_name,
            logo: connection.aspsp_logo.clone(),
        })
        .await;
    };

    if bank.logo.as_deref().is_none_or(str::is_empty)
        && let Some(logo) = connection.aspsp_logo.as_deref().filter(|logo| !logo.is_empty())
    {
        update!(bank {
            logo: Some(logo.to_owned())
        })
        .await?;
    }

    Ok(bank)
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

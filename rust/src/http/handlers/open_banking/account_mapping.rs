//! `AccountMappingController`: choosing what becomes of each account a new connection brought, a
//! new account, one the user already had, or none.

use laravel::inertia::{self, props};
use laravel::model::update;
use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::{Map, Value};

use super::{authorized_request, existing_account, owned, unconnected_accounts, users_account};
use crate::actions::open_banking::{
    SyncedAccount, create_accounts_from_pending, create_synced_account, link_account, public_bank_with_logo,
};
use crate::enums::{BankingConnectionStatus, BankingSyncTrigger};
use crate::jobs::banking::SyncBankingConnectionJob;
use crate::locale::translate;
use crate::models::{BankingConnection, User};
use crate::rules::{RawInput, array_entries, trimmed_object};
use crate::services::banking::account_name;
use crate::support::loose_casts;

/// The mapping screen for a connection awaiting one. With nothing to map it goes back where the
/// user came from, and with nothing mappable it closes the connection rather than leave it waiting
/// for a choice that can't be made. During the onboarding the accounts hub shows the chooser itself.
// @parity route:GET /open-banking/connections/{connection}/map-accounts
// @parity inertia:open-banking/map-accounts
pub async fn show(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Response> {
    let mut connection: BankingConnection = request.model("connection").await?;
    owned(&user, &connection)?;

    if !connection.has_pending_accounts() {
        return Ok(back_to_accounts(&user).into_response());
    }

    if connection.has_malformed_pending_accounts() {
        return Err(laravel::Error::msg("a pending account is not an array"));
    }
    let bank_accounts: Vec<Value> = connection.mappable_pending_accounts().into_iter().cloned().collect();
    if bank_accounts.is_empty() {
        create_accounts_from_pending(&user, &mut connection).await?;
        let refusal =
            translate("Your bank did not provide an identifier for any of its accounts, so they cannot be synced.");

        return Ok(back_to_accounts(&user).with("error", refusal).into_response());
    }

    if !user.is_onboarded() {
        return Ok(Redirect::to(laravel::url::to("/onboarding?step=create-account")).into_response());
    }

    let existing_accounts = unconnected_accounts(&user).await?;
    let unmappable_account_names = connection.unmappable_pending_account_names();

    Ok(inertia::render(
        "open-banking/map-accounts",
        props! {
            connection => connection,
            bankAccounts => bank_accounts,
            existingAccounts => existing_accounts,
            unmappableAccountNames => unmappable_account_names,
        },
    )
    .into_response())
}

/// What the user chose for one of the bank's accounts.
struct Mapping {
    bank_account_uid: String,
    choice: Choice,
}

enum Choice {
    Create,
    Link(Uuid),
    Skip,
}

/// Applies the user's choices, activates the connection and syncs it. Only the first post of a
/// mapping does: a second one lands in the same place, and one from a page left open while the
/// connection broke is sent back to reconnect it.
// @parity route:POST /open-banking/connections/{connection}/map-accounts
pub async fn store(Authenticated(user): Authenticated<User>, request: Request) -> laravel::Result<Redirect> {
    let mut connection: BankingConnection = request.model("connection").await?;
    authorized_request(&user, &connection)?;
    let mappings = validated_mappings(&user, &trimmed_object(request.parse()?)).await?;

    let mapped = connection
        .map_once(async |connection| {
            apply(mappings, &user, connection).await?;
            update!(connection {
                status: BankingConnectionStatus::Active,
                pending_accounts_data: None::<Value>,
                error_message: None::<String>,
                consecutive_sync_failures: 0,
            })
            .await?;

            Ok(())
        })
        .await?;
    if mapped {
        SyncBankingConnectionJob::queue_for(&connection, BankingSyncTrigger::AccountMapping).await?;
    } else if !connection.is_active() {
        return Ok(back_to_accounts(&user).with("error", translate("Reconnect this bank to load its accounts again.")));
    }

    Ok(back_to_accounts(&user).with("success", "Bank account connected successfully."))
}

/// Creates or links an account for each of the connection's pending ones, as the user chose.
async fn apply(mappings: Vec<Mapping>, user: &User, connection: &BankingConnection) -> laravel::Result<()> {
    let bank = public_bank_with_logo(connection).await?;
    let pending = pending_by_uid(connection);
    let fallback_name = format!("{} Account", connection.aspsp_name);

    for mapping in mappings {
        let Some(data) = pending
            .iter()
            .rev()
            .find(|(uid, _)| *uid == mapping.bank_account_uid)
            .map(|(_, data)| *data)
            .filter(|data| loose_casts::bool(data))
        else {
            continue;
        };

        match mapping.choice {
            Choice::Create => {
                let synced = SyncedAccount {
                    uid: Some(mapping.bank_account_uid.clone()),
                    name: account_name::format(data, &fallback_name),
                    currency: data["currency"].as_str(),
                    iban: data["account_id"]["iban"].as_str().map(ToOwned::to_owned),
                };
                create_synced_account(user, connection, &bank, synced).await?;
            }
            // An account that isn't theirs, or is gone, is left alone: the request can't rule it
            // out and nothing needs it.
            Choice::Link(account_id) => {
                if let Some(mut account) = users_account(user, account_id).await? {
                    let iban = data["account_id"]["iban"].as_str().map(ToOwned::to_owned);
                    link_account(user, &mut account, (connection, &bank), &mapping.bank_account_uid, iban).await?;
                }
            }
            Choice::Skip => {}
        }
    }

    Ok(())
}

/// The pending accounts by their `uid` as PHP's `keyBy('uid')` reads it, a later one winning.
fn pending_by_uid(connection: &BankingConnection) -> Vec<(String, &Value)> {
    connection
        .pending_accounts()
        .map(|account| (loose_casts::string(&account["uid"]).unwrap_or_default(), account))
        .collect()
}

/// Where a user goes once a connection is dealt with: the accounts hub mid-onboarding, the
/// connections page once they are through it.
fn back_to_accounts(user: &User) -> Redirect {
    Redirect::to(laravel::url::to(if user.is_onboarded() {
        "/settings/connections"
    } else {
        "/onboarding?step=create-account"
    }))
}

/// `MapAccountsRequest`: `mappings` `required|array|min:1`, and for each mapping
/// `bank_account_uid` `required|string`, `action` `required|in:create,link,skip` and
/// `existing_account_id` `nullable|uuid|required_if:mappings.*.action,link` and one of the user's
/// accounts, trashed ones included. Laravel checks one field of every mapping before the next
/// field, which orders the errors.
// @parity form-request:App\Http\Requests\OpenBanking\MapAccountsRequest
async fn validated_mappings(user: &User, input: &Map<String, Value>) -> laravel::Result<Vec<Mapping>> {
    const NONE_TO_MAP: &str = "There are no accounts to map.";

    let mut checks = RawInput::naming_fields_as_written();
    let items = match input.get("mappings") {
        Some(value @ (Value::Array(_) | Value::Object(_))) if crate::rules::filled(Some(value)) => {
            array_entries(Some(value))
        }
        Some(value) if crate::rules::filled(Some(value)) => {
            checks.reject("mappings", "The mappings field must be an array.");
            Vec::new()
        }
        _ => {
            checks.reject("mappings", NONE_TO_MAP);
            Vec::new()
        }
    };

    let mut uids = Vec::with_capacity(items.len());
    for (key, item) in &items {
        let field = format!("mappings.{key}.bank_account_uid");
        uids.push(if crate::rules::filled(item.get("bank_account_uid")) {
            checks.text(&field, &item["bank_account_uid"], usize::MAX)
        } else {
            checks.reject(
                &field,
                "This account cannot be mapped because your bank did not provide an identifier for it.",
            );
            None
        });
    }

    let mut actions = Vec::with_capacity(items.len());
    for (key, item) in &items {
        let field = format!("mappings.{key}.action");
        actions.push(
            checks
                .required(&field, item.get("action"))
                .and_then(|action| checks.one_of(&field, action, &["create", "link", "skip"])),
        );
    }

    let mut accounts = Vec::with_capacity(items.len());
    for (key, item) in &items {
        let field = format!("mappings.{key}.existing_account_id");
        accounts.push(match item.get("existing_account_id") {
            None | Some(Value::Null) => {
                if item.get("action").and_then(loose_casts::string).as_deref() == Some("link") {
                    checks.reject(&field, "Choose the account you want to link to.");
                }
                None
            }
            Some(value) => existing_account(user, &mut checks, (&field, &field), value).await?,
        });
    }

    let mappings = uids
        .into_iter()
        .zip(actions)
        .zip(accounts)
        .filter_map(|((uid, action), account)| {
            let choice = match action? {
                "create" => Choice::Create,
                "link" => Choice::Link(account?),
                _ => Choice::Skip,
            };

            Some(Mapping {
                bank_account_uid: uid?.to_owned(),
                choice,
            })
        })
        .collect();

    Ok(checks.validated(Some(mappings))?)
}

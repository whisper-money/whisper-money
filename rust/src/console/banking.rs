//! The bank connections' commands: `banking:sync`, which the scheduler runs every six hours,
//! `banking:cancel-free-enablebanking`, at month end, and support's `banking:disconnect`.

use indexmap::{IndexMap, IndexSet};
use laravel::console::{Console, command};
use laravel::mail;
use laravel::str::Uuid;
use laravel::time::ToSpan;

use super::console_output;
use crate::actions::open_banking::disconnect_banking_connection;
use crate::enums::{BankingConnectionStatus, BankingProvider, BankingSyncTrigger};
use crate::jobs::banking::{SyncAllBankingConnectionsJob, SyncBankingConnectionJob};
use crate::mail::banking::EnableBankingConnectionsCancelledEmail;
use crate::models::concerns::SoftDeletes;
use crate::models::{BankingConnection, User};
use crate::queue::EMAILS;
use crate::rules::laravel_uuid;
use crate::support::strings;

/// Sync transactions and balances for all active banking connections
// @parity command:banking:sync
#[command("banking:sync")]
pub async fn sync_banking_connections(
    /// Filter by user email address
    #[arg(long)]
    user: Option<String>,
    /// Filter by banking connection ID
    #[arg(long)]
    connection: Option<String>,
    /// Run synchronously instead of dispatching to the queue
    #[arg(long)]
    sync: bool,
    /// Force a full sync instead of incremental
    #[arg(long)]
    full: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let user_email = user.filter(|email| !email.is_empty() && email != "0");
    let connection_id = connection.filter(|id| !id.is_empty() && id != "0");

    if user_email.is_none() && connection_id.is_none() {
        if sync {
            console.error("The --sync option requires --user and/or --connection filters.");
            return Ok(1);
        }
        SyncAllBankingConnectionsJob { full_sync: full }.dispatch().await?;
        console.info("Banking sync jobs dispatched for all active connections.");
        return Ok(0);
    }

    let mut filter = BankingConnection::eligible_for_scheduled_sync() & BankingConnection::not_deleted();
    if let Some(id) = &connection_id {
        // An id that isn't a UUID matches no connection, as PHP's `where('id', …)` finds none.
        filter &= match id.parse::<Uuid>() {
            Ok(id) => BankingConnection::id.eq(id),
            Err(_) => BankingConnection::id.is_in(Vec::<Uuid>::new()),
        };
    }
    if let Some(email) = &user_email {
        let Some(user) = User::query()
            .filter(User::email.eq(email) & User::not_deleted())
            .first()
            .await?
        else {
            console.error(format!("User with email '{email}' not found."));
            return Ok(1);
        };
        filter &= BankingConnection::user_id.eq(user.id);
    }

    let connections = BankingConnection::query().filter(filter).get().await?;
    if connections.is_empty() {
        console.warn("No active banking connections found matching the given filters.");
        return Ok(0);
    }

    for connection in &connections {
        if sync {
            let provider = serde_json::to_value(connection.provider)?;
            let provider = provider.as_str().unwrap_or_default();
            console.info(format!("Syncing {provider} connection {}...", connection.id));
            SyncBankingConnectionJob {
                banking_connection: connection.clone(),
                full_sync: full,
                trigger: BankingSyncTrigger::Command,
                psu_headers: None,
            }
            .dispatch_sync()
            .await?;
            console.info(format!("Finished syncing {provider} connection {}.", connection.id));
        } else {
            SyncBankingConnectionJob::queue_with(connection, full, BankingSyncTrigger::Command).await?;
        }
    }

    let verb = if sync { "synced" } else { "dispatched" };
    console.info(format!(
        "Banking sync jobs {verb} for {} connection(s).",
        connections.len()
    ));

    Ok(0)
}

/// Close Enable Banking connections for free users at month end
// @parity command:banking:cancel-free-enablebanking
#[command("banking:cancel-free-enablebanking")]
pub async fn cancel_free_enable_banking_connections(console: &mut Console) -> laravel::Result<u8> {
    let cutoff = laravel::now().timestamp() - 6.hours();
    let connections = BankingConnection::query()
        .filter(
            BankingConnection::owner_exists()
                & BankingConnection::not_deleted()
                & BankingConnection::provider.eq(BankingProvider::EnableBanking)
                & BankingConnection::status.ne(BankingConnectionStatus::Revoked)
                & BankingConnection::created_at.le(cutoff),
        )
        .with(BankingConnection::user)
        .get()
        .await?;
    if connections.is_empty() {
        console_output::info(console, "No eligible Enable Banking connections found for free users.");
        return Ok(0);
    }

    let mut by_user: IndexMap<Uuid, Vec<BankingConnection>> = IndexMap::new();
    for connection in connections {
        by_user.entry(connection.user_id).or_default().push(connection);
    }

    let (mut revoked, mut skipped) = (0, 0);
    for mut connections in by_user.into_values() {
        let user = User::clone(&connections[0].user);
        // A paused plan is not the free plan: the pause promised the banks would still be there
        // when it ends.
        if !user.is_on_free_plan().await? {
            skipped += connections.len();
            continue;
        }

        for connection in &mut connections {
            disconnect_banking_connection(connection, false).await?;
            revoked += 1;
        }

        if user.can_receive_emails().await? {
            mail::to((user.email.as_str(), user.name.as_str()))
                .queue(EnableBankingConnectionsCancelledEmail {
                    user: user.clone(),
                    removed_connections_count: i64::try_from(connections.len())?,
                })
                .on_queue(EMAILS)
                .await?;
        }
    }

    console_output::info(
        console,
        &format!("Revoked {revoked} Enable Banking connection(s). Skipped paid users: {skipped}."),
    );

    Ok(0)
}

/// Disconnect (soft-delete) banking connections and revoke their session on the provider
// @parity command:banking:disconnect
#[command("banking:disconnect")]
pub async fn disconnect_banking_connections(
    /// One or more banking connection IDs, comma-separated
    ids: String,
    /// Also delete linked accounts, transactions and balances
    #[arg(long)]
    delete_accounts: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let ids: IndexSet<&str> = ids
        .split(',')
        .map(strings::trim)
        .filter(|id| !id.is_empty() && *id != "0")
        .collect();
    if ids.is_empty() {
        console_output::error(console, "No connection IDs provided.");
        return Ok(1);
    }

    let mut connections = BankingConnection::query()
        .filter(
            BankingConnection::id.is_in(ids.iter().filter_map(|id| laravel_uuid(id)).collect::<Vec<Uuid>>())
                & BankingConnection::not_deleted(),
        )
        .get()
        .await?;

    // As text, like PHP: an id typed in uppercase is found by the database and still reported.
    let found: Vec<String> = connections.iter().map(|connection| connection.id.to_string()).collect();
    let missing: Vec<&str> = ids
        .into_iter()
        .filter(|id| !found.iter().any(|found| found == id))
        .collect();
    for id in &missing {
        console_output::warn(console, &format!("Connection not found: {id}"));
    }
    if connections.is_empty() {
        console_output::error(console, "No matching banking connections found.");
        return Ok(1);
    }

    let mut disconnected = 0;
    for connection in &mut connections {
        match disconnect_banking_connection(connection, delete_accounts).await {
            Ok(()) => {
                console_output::info(
                    console,
                    &format!("Disconnected connection {} ({}).", connection.id, connection.aspsp_name),
                );
                disconnected += 1;
            }
            Err(error) => console_output::error(console, &format!("Failed to disconnect {}: {error}", connection.id)),
        }
    }
    console_output::info(
        console,
        &format!("Disconnected {disconnected} of {} connection(s).", connections.len()),
    );

    Ok(u8::from(!missing.is_empty() || disconnected != connections.len()))
}

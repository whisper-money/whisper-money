//! The bank connections' commands: `banking:sync`, which the scheduler runs every six hours.

use laravel::console::{Console, command};
use laravel::str::Uuid;

use crate::enums::BankingSyncTrigger;
use crate::jobs::banking::{SyncAllBankingConnectionsJob, SyncBankingConnectionJob};
use crate::models::concerns::SoftDeletes;
use crate::models::{BankingConnection, User};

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

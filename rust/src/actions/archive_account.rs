//! `App\Actions\SetAccountArchived`.
//!
//! Archiving records the moment it happened, so the account stops counting from then on without
//! touching the history it already has; unarchiving clears it. A connected account also stops
//! syncing: it is detached from its connection, and a connection left without accounts is closed.
//! Reconnecting means going through the bank again, which is why unarchiving can't undo that half.

use laravel::db;
use laravel::model::update;
use laravel::time::Timestamp;

use crate::actions::open_banking::disconnect_banking_connection;
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, BankingConnection};

/// Archives the account, or brings it back.
///
/// # Errors
///
/// Fails when the database can't be written.
pub async fn set_archived(account: &mut Account, archived: bool) -> laravel::Result<()> {
    let orphaned_connection = db::transaction(async |_| {
        // To the second, as Eloquent writes it: MySQL would round a fraction up into the next one.
        let archived_at = archived
            .then(|| Timestamp::from_second(laravel::now().timestamp().as_second()))
            .transpose()?;
        update!(account { archived_at }).await?;

        if archived {
            detach_from_bank(account).await
        } else {
            Ok(None)
        }
    })
    .await?;

    // Revoking talks to the provider, so it stays outside the transaction: a slow bank would
    // otherwise hold the connection row locked.
    if let Some(mut connection) = orphaned_connection {
        disconnect_banking_connection(&mut connection, false).await?;
    }

    Ok(())
}

/// The connection, only when this was the last account hanging off it: the other accounts of the
/// same bank must keep syncing. The row is locked, as two accounts archived at once would
/// otherwise both see it empty and close it twice.
async fn detach_from_bank(account: &mut Account) -> laravel::Result<Option<BankingConnection>> {
    let Some(connection_id) = account.banking_connection_id else {
        return Ok(None);
    };

    let connection = BankingConnection::query()
        .filter(BankingConnection::id.eq(connection_id) & BankingConnection::not_deleted())
        .lock_for_update()
        .first()
        .await?;

    update!(account {
        banking_connection_id: None,
        external_account_id: None::<String>,
    })
    .await?;

    let Some(connection) = connection else {
        return Ok(None);
    };

    let has_accounts = connection.accounts().exists().await?;

    Ok((!has_accounts).then_some(connection))
}

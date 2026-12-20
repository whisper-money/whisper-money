//! `user:delete` and `user:delete-manual-account-data`: support tools that delete a user, or the
//! data of a user's manual accounts.
//!
//! PHP asks its confirmations through Symfony, which reads piped answers from stdin. These go
//! through the framework's prompts instead: a terminal gets the prompt, and anything else (`-n`, or
//! stdin that isn't a terminal) takes the default answer, which is always "no".

use laravel::console::{Console, command};
use laravel::db;

use crate::actions::open_banking::disconnect_banking_connection;
use crate::actions::subscriptions;
use crate::console::php_output;
use crate::enums::BankingProvider;
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, AccountBalance, BankingConnection, Subscription, Transaction, User};

/// Mark a user as deleted while preserving their data
// Partial until D6 ports cancelling in Stripe: a user with a subscription Stripe holds is left as
// they are, and the command fails.
// @parity command:user:delete partial
#[command("user:delete")]
pub async fn delete_user(
    /// The email address of the user to delete
    email: String,
    /// Skip the confirmation prompts
    #[arg(long)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let Some(mut user) = User::query().filter(User::email.eq(&email)).first().await? else {
        php_output::error(console, &format!("User with email '{email}' not found."));
        return Ok(1);
    };

    if user.is_deleted() {
        php_output::info(console, &format!("User '{email}' is already marked as deleted."));
        return Ok(0);
    }

    let subscription = user.collectable_subscription().await?;
    let mut connections = BankingConnection::query()
        .filter(
            BankingConnection::user_id.eq(user.id)
                & BankingConnection::provider.eq(BankingProvider::EnableBanking)
                & BankingConnection::not_deleted(),
        )
        .get()
        .await?;

    let confirmed = force || confirm_deletion(console, &user, subscription.as_ref(), connections.len()).await?;
    if !confirmed {
        php_output::info(
            console,
            "Deletion cancelled. Pass --force to confirm without being prompted.",
        );
        return Ok(0);
    }

    if let Some(mut subscription) = subscription {
        // TODO(D6): `cancel_now` can't cancel in Stripe yet. PHP would throw on a Stripe error
        // before touching anything else, so the user is left as they are and the command fails.
        if !subscriptions::cancel_now(&user, &mut subscription).await? {
            php_output::error(
                console,
                &format!(
                    "Cancelling a subscription in Stripe isn't ported yet: '{}' was left as it is. Cancel it in Stripe, or run the PHP command.",
                    user.email
                ),
            );
            return Ok(1);
        }
        php_output::info(console, &format!("Cancelled Stripe subscription for '{}'.", user.email));
    }

    for connection in &mut connections {
        disconnect_banking_connection(connection, false).await?;
    }
    if !connections.is_empty() {
        php_output::info(
            console,
            &format!(
                "Revoked {} Enable Banking connection(s) for '{}'.",
                connections.len(),
                user.email
            ),
        );
    }

    user.mark_as_deleted().await?;
    php_output::info(
        console,
        &format!("User '{email}' has been marked as deleted. Their data remains in the database."),
    );

    Ok(0)
}

/// `confirmDeletion()`: asks about everything the deletion takes with it, stopping at the first
/// "no".
async fn confirm_deletion(
    console: &mut Console,
    user: &User,
    subscription: Option<&Subscription>,
    connections: usize,
) -> laravel::Result<bool> {
    let question = format!(
        "Are you sure you want to mark user '{}' ({}) as deleted? Their data will be preserved.",
        user.name, user.email
    );
    if !console.confirm(question).default(false).await? {
        return Ok(false);
    }

    if let Some(subscription) = subscription {
        let question = format!(
            "User '{}' has a chargeable Stripe subscription ({}). Cancel it before deleting the user?",
            user.email, subscription.stripe_status
        );
        if !console.confirm(question).default(false).await? {
            return Ok(false);
        }
    }

    if connections == 0 {
        return Ok(true);
    }
    let question = format!(
        "User '{}' has {connections} Enable Banking connection(s). Revoke them and keep linked accounts as manual accounts?",
        user.email
    );
    Ok(console.confirm(question).default(false).await?)
}

/// Delete all transactions and balances of a user's non-connected accounts
// @parity command:user:delete-manual-account-data
#[command("user:delete-manual-account-data")]
pub async fn delete_manual_account_data(
    /// The email address of the user
    email: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    let Some(user) = User::query().filter(User::email.eq(&email)).first().await? else {
        php_output::error(console, &format!("User with email '{email}' not found."));
        return Ok(1);
    };

    let account_ids = Account::query()
        .filter(Account::user_id.eq(user.id) & Account::banking_connection_id.is_null() & Account::not_deleted())
        .pluck(Account::id)
        .await?;
    if account_ids.is_empty() {
        php_output::info(console, &format!("User '{email}' has no non-connected accounts."));
        return Ok(0);
    }

    // Soft-deleted transactions are counted and purged too: PHP's `forceDelete()` runs on the base
    // query.
    let transactions = || Transaction::query().filter(Transaction::account_id.is_in(account_ids.clone()));
    let balances = || AccountBalance::query().filter(AccountBalance::account_id.is_in(account_ids.clone()));
    let (transaction_count, balance_count) = (transactions().count().await?, balances().count().await?);

    let question = format!(
        "Delete {transaction_count} transaction(s) and {balance_count} balance(s) across {} non-connected account(s) of '{}'?",
        account_ids.len(),
        user.email
    );
    if !console.confirm(question).default(false).await? {
        php_output::info(console, "Deletion cancelled.");
        return Ok(0);
    }

    db::transaction(async |_| {
        transactions().delete().await?;
        balances().delete().await
    })
    .await?;

    php_output::info(
        console,
        &format!(
            "Deleted {transaction_count} transaction(s) and {balance_count} balance(s) for '{}'.",
            user.email
        ),
    );

    Ok(0)
}

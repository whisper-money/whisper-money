//! One-off backfills run by hand after a migration: `app:backfill-user-currency-code` and
//! `spaces:backfill`. Both are idempotent, so a second run changes nothing.

use laravel::console::{Console, command};
use laravel::db::{self, col, values};
use laravel::stream::TryStreamExt;

use crate::console::console_output;
use crate::models::concerns::SoftDeletes;
use crate::models::{Account, Space, User};
use crate::rules::cast_to_int;

/// Backfill currency_code for users based on their first account
///
/// `users.currency_code` has been NOT NULL with a USD default since it was added, so no user
/// is ever found and the run ends at "nothing to do". PHP's progress bar, for the users it
/// would update, is left out with the branch that can't run.
// @parity command:app:backfill-user-currency-code
#[command("app:backfill-user-currency-code")]
pub async fn backfill_user_currency_code(console: &mut Console) -> laravel::Result<u8> {
    console_output::info(console, "Starting currency code backfill...");

    let has_accounts =
        db::exists(Account::query().filter(col("accounts.user_id").eq(col("users.id")) & Account::not_deleted()));
    let users = User::query()
        .filter(col("currency_code").is_null() & User::not_deleted() & has_accounts)
        .get()
        .await?;
    if users.is_empty() {
        console_output::info(console, "No users found that need currency code backfill.");
        return Ok(0);
    }

    console_output::info(console, &format!("Found {} users to update.", users.len()));
    let mut updated = 0;
    for mut user in users {
        let first = Account::query()
            .filter(Account::user_id.eq(user.id) & Account::not_deleted())
            .order_by(Account::created_at)
            .first()
            .await?;
        if let Some(account) = first.filter(|account| !account.currency_code.is_empty()) {
            user.update().currency_code(account.currency_code).await?;
            updated += 1;
        }
    }
    console.new_line();
    console_output::info(
        console,
        &format!("Successfully updated {updated} users with currency codes."),
    );

    Ok(0)
}

/// The tables whose rows `spaces:backfill` stamps with their owner's personal space.
const OWNED_TABLES: [&str; 8] = [
    "accounts",
    "banking_connections",
    "transactions",
    "categories",
    "labels",
    "budgets",
    "automation_rules",
    "saved_filters",
];

/// Provision a personal space for every user and stamp their existing rows with it
///
/// Soft-deleted users and rows are included, so a restored account keeps its data. A
/// `--chunk` of 0 does nothing, as PHP's `chunkById` takes no page; any other size only
/// paginates the same work.
// @parity command:spaces:backfill
#[command("spaces:backfill")]
pub async fn backfill_spaces(
    /// Users processed per batch
    #[arg(long, default_value = "500", num_args = 0..=1, default_missing_value = "")]
    chunk: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    // PHP casts the option with `(int)`, so it stays a string here. `chunkById` takes no page of
    // 0 rows, and a negative size sets no limit: one page of everything.
    let chunk = cast_to_int(&chunk);
    let page = u64::try_from(chunk).unwrap_or(u64::from(u32::MAX));

    console_output::info(console, "Provisioning personal spaces…");
    if chunk != 0 {
        let mut pages = User::query().filter(User::current_space_id.is_null()).chunk_by_id(page);
        while let Some(users) = pages.try_next().await? {
            for mut user in users {
                user.provision_personal_space().await?;
            }
        }
    }

    console_output::info(console, "Backfilling space_id on owned rows…");
    if chunk != 0 {
        let mut pages = Space::query().filter(Space::personal.eq(true)).chunk_by_id(page);
        while let Some(spaces) = pages.try_next().await? {
            for space in spaces {
                for table in OWNED_TABLES {
                    db::table(table)
                        .filter(col("space_id").is_null() & col("user_id").eq(space.owner_id))
                        .update(values! { space_id: space.id })
                        .await?;
                }
            }
        }
    }

    console_output::info(console, "Done.");

    Ok(0)
}

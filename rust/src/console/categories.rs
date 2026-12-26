//! `categories:reset`: a support tool that puts a user's categories back to the defaults.

use laravel::console::{Console, command};
use laravel::db::col;

use crate::actions::default_categories::create_default_categories;
use crate::console::php_output;
use crate::http::middleware::current_language;
use crate::models::concerns::SoftDeletes;
use crate::models::{Category, User};
use crate::support::email;

/// Delete all categories for a user and create the default ones
// @parity command:categories:reset
#[command("categories:reset")]
pub async fn reset_categories(
    /// The ID or email of the user
    user: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    let identifier = if email::is_valid(&user) {
        col("email")
    } else {
        col("id")
    };
    let Some(mut found) = User::query()
        .filter(identifier.eq(&user) & User::not_deleted())
        .first()
        .await?
    else {
        php_output::error(console, &format!("User not found: {user}"));
        return Ok(1);
    };

    php_output::info(
        console,
        &format!("Resetting categories for user: {} ({})", found.name, found.email),
    );

    let owner = found.id;
    let categories = || Category::query().filter(Category::user_id.eq(owner) & Category::not_deleted());
    let existing = categories().count().await?;
    if existing > 0 {
        // `forceDelete()` runs on the base query, past the soft-delete scope the count applied:
        // the user's deleted categories go too.
        Category::query().filter(Category::user_id.eq(owner)).delete().await?;
        php_output::info(console, &format!("Deleted {existing} existing categories."));
    } else {
        php_output::info(console, "No existing categories found.");
    }

    create_default_categories(&mut found, &current_language()).await?;

    let created = categories().count().await?;
    php_output::info(console, &format!("Created {created} default categories."));
    console.new_line();
    php_output::info(console, "✓ Categories reset successfully!");

    Ok(0)
}

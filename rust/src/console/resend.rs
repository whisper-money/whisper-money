//! `resend:sync`: adds every user to the Resend contacts.

use laravel::console::{Console, command};

use crate::console::console_output;
use crate::models::User;
use crate::models::concerns::SoftDeletes;
use crate::services::resend::{ContactError, ResendService};

/// Sync all users to Resend contacts
// @parity command:resend:sync
#[command("resend:sync")]
pub async fn sync_resend_contacts(console: &mut Console) -> laravel::Result<u8> {
    let Some(resend) = ResendService::configured().await? else {
        console_output::error(console, "Resend API key not configured.");
        return Ok(1);
    };

    // `User::all()`, which leaves out the soft-deleted ones.
    let users = User::query().filter(User::not_deleted()).get().await?;
    if users.is_empty() {
        console_output::info(console, "No users to sync.");
        return Ok(0);
    }

    console_output::info(console, &format!("Syncing {} users to Resend...", users.len()));
    // The bar holds the console while it runs, so the failures are written once it has finished.
    let mut progress = console.progress(users.len() as u64, "")?;
    let mut failures = Vec::new();
    let mut aborted = None;
    for user in &users {
        match resend.create_contact(user).await {
            Ok(()) => {}
            Err(ContactError::Exception(message)) => failures.push(format!("Failed to sync {}: {message}", user.email)),
            Err(error @ ContactError::NotAnArray(_)) => {
                aborted = Some(error);
                break;
            }
        }
        progress.advance(1);
    }
    progress.finish("")?;
    for failure in &failures {
        console.new_line();
        console_output::warn(console, failure);
    }
    if let Some(error) = aborted {
        return Err(error.into());
    }
    let failed = failures.len();
    console.new_line();
    console.new_line();

    console_output::info(console, &format!("Synced {} users to Resend.", users.len() - failed));
    if failed > 0 {
        console_output::warn(console, &format!("Failed to sync {failed} users."));
    }

    Ok(u8::from(failed > 0))
}

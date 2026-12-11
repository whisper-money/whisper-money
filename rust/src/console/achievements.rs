//! `App\Console\Commands\SweepAchievementsCommand`.

use laravel::console::{Console, command};
use laravel::str::Uuid;
use laravel::stream::TryStreamExt;

use crate::models::User;
use crate::models::concerns::SoftDeletes;
use crate::services::achievements::awarder;

/// Record the achievements every user has earned.
///
/// Looks through everyone who finished onboarding (the seeded accounts included) once a day. A
/// reader whose sweep fails is reported and skipped: one broken history must not cost everybody
/// else their medals.
// @parity command:achievements:sweep partial
// Missing: the day-one `SendAchievementsEmailJob` after an announced batch, which comes with the
// drip emails (E2b).
#[command("achievements:sweep")]
pub async fn sweep_achievements(
    /// Only this user, by id or email.
    #[arg(long)]
    user: Option<String>,
    /// Record without telling anyone.
    #[arg(long)]
    quiet_notifications: bool,
    console: &mut Console,
) -> laravel::Result<()> {
    let mut candidates = User::not_deleted() & User::onboarded_at.is_not_null();
    if let Some(only) = &user {
        candidates &= match only.parse::<Uuid>() {
            Ok(id) => User::id.eq(id) | User::email.eq(only),
            Err(_) => User::email.eq(only),
        };
    }

    let (mut swept, mut awarded) = (0, 0);
    let mut pages = User::query().filter(candidates).order_by(User::id).chunk(100);
    while let Some(users) = pages.try_next().await? {
        for mut user in users {
            swept += 1;
            match awarder::sweep(&mut user, !quiet_notifications).await {
                Ok(recorded) => awarded += recorded.len(),
                Err(error) => {
                    tracing::error!(user = %user.id, %error, "achievements sweep failed");
                    console.warn(format!("Skipped {}: {error}", user.email));
                }
            }
        }
    }

    console.info(format!("Swept {swept} user(s), awarded {awarded} achievement(s)."));

    Ok(())
}

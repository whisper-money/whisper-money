//! Fortify's routes, as the PHP app configures them (`config/fortify.php`,
//! `FortifyServiceProvider`).

pub mod email_verification;
pub mod new_password;
pub mod password_confirmation;
pub mod password_reset_link;
pub mod registration;
pub mod session;

use laravel::auth::Auth;

use crate::events::Login;
use crate::models::User;

/// Logs the user in through the session guard, which gives the session a new ID, and dispatches
/// `Login`, as Laravel's `SessionGuard::login()` does.
async fn log_in(auth: &Auth<User>, user: User, remember: bool) -> laravel::Result<()> {
    auth.login(&user).remember(remember).await?;

    Login {
        guard: "web".to_owned(),
        user,
        remember,
    }
    .dispatch()
    .await
}

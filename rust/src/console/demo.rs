//! `demo:reset`: `App\Console\Commands\ResetDemoAccountCommand`, which puts the public demo, the
//! press account, the app-store reviewer's or a named account back to its dataset. The seeding is
//! [`crate::services::demo::seeder`].

use laravel::console::{Console, command};
use laravel::prelude::*;

use crate::config::accounts::Accounts;
use crate::console::console_output;
use crate::services::demo::Dataset;
use crate::services::demo::seeder::{Imported, Seeder};
use crate::support::mersenne_twister::RandomSource;

/// The account a run reseeds, in PHP's order of precedence: `--press`, `--review`, `--email`, and
/// the public demo when none is given.
enum Target {
    Press,
    Review,
    Named { email: String, password: String },
    Demo,
}

impl Target {
    fn from_options(press: bool, review: bool, email: String, password: String) -> Self {
        if press {
            Self::Press
        } else if review {
            Self::Review
        } else if email.is_empty() {
            Self::Demo
        } else {
            Self::Named { email, password }
        }
    }

    /// The e-mail and password to seed, when both are filled.
    fn credentials(&self, accounts: &Accounts) -> Option<(String, String)> {
        let (email, password) = match self {
            Self::Press => (
                accounts.press_email.as_str(),
                accounts.press_password.as_deref().unwrap_or_default(),
            ),
            Self::Review => (
                accounts.review_email.as_str(),
                accounts.review_password.as_deref().unwrap_or_default(),
            ),
            Self::Named { email, password } => (email.as_str(), password.as_str()),
            Self::Demo => (accounts.demo_email.as_str(), accounts.demo_password.as_str()),
        };

        (!email.is_empty() && !password.is_empty()).then(|| (email.to_owned(), password.to_owned()))
    }

    const fn missing_credentials(&self) -> &'static str {
        match self {
            Self::Press => "Press configuration not set. Please set PRESS_EMAIL and PRESS_PASSWORD in .env",
            Self::Review => "Review configuration not set. Please set REVIEW_EMAIL and REVIEW_PASSWORD in .env",
            Self::Named { .. } => "Pass --password together with --email.",
            Self::Demo => "Demo configuration not set. Please set DEMO_EMAIL and DEMO_PASSWORD in .env",
        }
    }

    fn dataset(&self) -> Dataset {
        match self {
            Self::Press => Dataset::press(),
            Self::Review => Dataset::review(),
            Self::Named { .. } | Self::Demo => Dataset::demo(),
        }
    }
}

/// Reset the demo, press or reviewer account with fresh data
// @parity command:demo:reset
#[command("demo:reset")]
#[allow(clippy::fn_params_excessive_bools, reason = "the command's own switches")]
pub async fn reset_demo_account(
    /// Create or reset the shared press account (config app.press.*) on Spanish data
    #[arg(long)]
    press: bool,
    /// Create or reset the app-store reviewer account (config app.review.*) in English, with --imported
    #[arg(long)]
    review: bool,
    /// Create or reset this account instead of the configured demo user
    #[arg(long)]
    email: Option<String>,
    /// Password for --email
    #[arg(long)]
    password: Option<String>,
    /// Mark one account's transactions as bank-imported, so the read-only protections can be demonstrated
    #[arg(long)]
    imported: bool,
    random: Inject<RandomSource>,
    console: &mut Console,
) -> laravel::Result<u8> {
    let accounts = Accounts::current().await?;
    let target = Target::from_options(press, review, email.unwrap_or_default(), password.unwrap_or_default());

    // Only the public demo answers to `DEMO_ENABLED`.
    if matches!(target, Target::Demo) && !accounts.demo_enabled {
        console_output::info(console, "Demo account is not enabled");
        return Ok(0);
    }

    let Some((email, password)) = target.credentials(&accounts) else {
        console_output::error(console, target.missing_credentials());
        return Ok(1);
    };

    // PHP reads `--review` on its own here, so `--press --review` marks every ledger.
    let imported = if review {
        Imported::All
    } else if imported {
        Imported::First
    } else {
        Imported::None
    };

    Seeder::new(target.dataset(), random.generator()?, console)
        .reset(&email, &password, imported)
        .await?;

    Ok(0)
}

/// Whether the press account has a password to seed it with: its daily reset waits for one.
///
/// # Errors
///
/// When a test's config override doesn't deserialize.
pub async fn press_account_configured() -> laravel::Result<bool> {
    Ok(is_set(Accounts::current().await?.press_password))
}

/// [`press_account_configured`] for the reviewer account.
///
/// # Errors
///
/// When a test's config override doesn't deserialize.
pub async fn review_account_configured() -> laravel::Result<bool> {
    Ok(is_set(Accounts::current().await?.review_password))
}

fn is_set(password: Option<String>) -> bool {
    password.is_some_and(|password| !password.trim().is_empty())
}

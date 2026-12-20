//! `feature:enable` and `feature:disable`: switch a Pennant feature of `app/Features` on or off for
//! one user, a random share of them, or every stored scope. Operators run them by name, so the
//! arguments, the output and the exit codes are PHP's.

use laravel::console::{Console, command};
use laravel::db;
use laravel::feature::{self, AnyFlag, HasFeatures};
use regex::Regex;
use std::sync::LazyLock;

use crate::console::php_output;
use crate::models::User;
use crate::models::concerns::SoftDeletes;

/// The namespace `ResolvesFeatures` looks a feature's name up in.
const NAMESPACE: &str = "App\\Features\\";

/// What enabling stores, as Pennant's `activate()` does: `true`, a rich feature's included.
const ON: serde_json::Value = serde_json::Value::Bool(true);

/// A rollout share, `40%`. PCRE's `$` also matches before a final newline.
static PERCENTAGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([0-9]{1,3})%\n?$").expect("a pattern"));

/// Enable a feature for a specific user or all users
// @parity command:feature:enable
#[command("feature:enable")]
pub async fn enable(
    /// The feature name (class name or string-based feature)
    feature: String,
    /// User email, "all" for everyone, or a percentage like "25%" for a random rollout
    target: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    let Some(flag) = resolve(&feature, console) else {
        return Ok(1);
    };

    if target == "all" {
        feature::everyone().activate_with(flag, ON).await?;
        php_output::info(console, &format!("Feature '{feature}' enabled for all users."));
        return Ok(0);
    }

    if let Some(percentage) = PERCENTAGE.captures(&target) {
        return enable_for_percentage(flag, &feature, percentage[1].parse().unwrap_or_default(), console).await;
    }

    let Some(user) = user(&target, console).await? else {
        return Ok(1);
    };
    user.features().activate_with(flag, ON).await?;
    php_output::info(
        console,
        &format!("Feature '{feature}' enabled for user '{}'.", user.email),
    );

    Ok(0)
}

/// Disable a feature for a specific user or all users
// @parity command:feature:disable
#[command("feature:disable")]
pub async fn disable(
    /// The feature name (class name or string-based feature)
    feature: String,
    /// User email or "all" for everyone
    target: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    let Some(flag) = resolve(&feature, console) else {
        return Ok(1);
    };

    if target == "all" {
        feature::everyone().deactivate(flag).await?;
        php_output::info(console, &format!("Feature '{feature}' disabled for all users."));
        return Ok(0);
    }

    let Some(user) = user(&target, console).await? else {
        return Ok(1);
    };
    user.features().deactivate(flag).await?;
    php_output::info(
        console,
        &format!("Feature '{feature}' disabled for user '{}'.", user.email),
    );

    Ok(0)
}

/// `resolveFeatureClass()`: the feature `App\Features\<name>`, the only kind the app defines (it
/// has no string-based ones). Reports the available ones when there is no such feature.
fn resolve(name: &str, console: &mut Console) -> Option<AnyFlag> {
    let flag = feature::find(&format!("{NAMESPACE}{name}"));
    if flag.is_none() {
        php_output::error(console, &format!("Feature '{name}' not found."));
        console.line(format!("Available features: {}", available()));
    }

    flag
}

/// `getAvailableFeatures()`: the class names under `app/Features`, sorted as the directory lists
/// them.
fn available() -> String {
    let mut names: Vec<String> = feature::defined()
        .filter_map(|flag| flag.name().strip_prefix(NAMESPACE).map(str::to_owned))
        .collect();
    names.sort_unstable();

    if names.is_empty() {
        "None".to_owned()
    } else {
        names.join(", ")
    }
}

/// The user with this address, deleted ones left out, or the error PHP prints without one.
async fn user(email: &str, console: &mut Console) -> laravel::Result<Option<User>> {
    let user = User::query()
        .filter(User::email.eq(email) & User::not_deleted())
        .first()
        .await?;
    if user.is_none() {
        php_output::error(console, &format!("User with email '{email}' not found."));
    }

    Ok(user)
}

/// `enableForPercentage()`: the feature on for that share of the current users, rounded up, drawn
/// at random.
async fn enable_for_percentage(
    flag: AnyFlag,
    name: &str,
    percentage: i64,
    console: &mut Console,
) -> laravel::Result<u8> {
    if !(1..=100).contains(&percentage) {
        php_output::error(console, "Percentage must be between 1 and 100.");
        return Ok(1);
    }

    let users = User::query().filter(User::not_deleted()).count().await?;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        reason = "PHP's (int) ceil() of a float"
    )]
    let count = (users as f64 * percentage as f64 / 100.0).ceil() as i64;

    let drawn = User::query()
        .filter(User::not_deleted())
        .order_by(db::random())
        .limit(count.unsigned_abs())
        .get()
        .await?;
    for user in &drawn {
        user.features().activate_with(&flag, ON).await?;
    }

    php_output::info(
        console,
        &format!("Feature '{name}' enabled for {count} users (~{percentage}% of current users)."),
    );

    Ok(0)
}

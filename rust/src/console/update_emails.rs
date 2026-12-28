//! `email:update`: queues one of the update emails (`resources/views/mail/updates`) for every user
//! of an audience, spread over days when there are more of them than `--per-day`.

use std::collections::HashMap;

use laravel::console::{Console, command};
use laravel::db::{self, Condition, col};
use laravel::str::Uuid;
use laravel::time::ToSpan;

use crate::config::accounts::Accounts;
use crate::config::subscriptions::Subscriptions;
use crate::console::console_output;
use crate::jobs::updates::SendUpdateEmailJob;
use crate::mail::updates;
use crate::models::concerns::SoftDeletes;
use crate::models::{Subscription, User};
use crate::pricing::{self, LATAM_TIER};
use crate::rules::cast_to_int;
use crate::services::stripe_prices;

/// Send update emails to all users using a markdown view template
// @parity command:email:update
#[allow(clippy::too_many_arguments, reason = "one argument per option of the command")]
#[command("email:update")]
pub async fn send_update_email(
    /// The view name (e.g., "jan-2026-updates")
    view: String,
    /// The tracking identifier (defaults to view name)
    identifier: Option<String>,
    /// Custom email subject (default: "Update from Whisper Money")
    #[arg(long)]
    subject: Option<String>,
    /// Who to send to: all, unsubscribed, active-low-price, cancelling-low-price
    #[arg(long, default_value = "all")]
    audience: String,
    /// How many emails to queue per day (SES allows 50,000)
    #[arg(long, default_value = "50000")]
    per_day: String,
    /// Exclude the shared demo and press accounts
    #[arg(long)]
    exclude_demo: bool,
    /// Send as a notice rather than a campaign, so it ignores the "Product news and offers" opt-out and carries no unsubscribe link. For mail the reader needs whatever they opted out of: a price change, an account about to be removed
    #[arg(long)]
    operational: bool,
    /// Skip confirmation prompt
    #[arg(long)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let mut identifier = identifier.unwrap_or_else(|| view.clone());
    let subject = subject.unwrap_or_else(|| "Update from Whisper Money".to_owned());
    let per_day = cast_to_int(&per_day).max(1);
    if force {
        // `--force` makes the send a new one, so the per-user dedupe lets it through again.
        identifier = format!("{identifier}_force_{}", laravel::now().timestamp().as_second());
    }

    if !updates::exists(&view) {
        console_output::error(console, &format!("View not found: mail.updates.{view}"));
        console_output::info(
            console,
            &format!("Please add the view `{view}` to `VIEWS` in rust/src/mail/updates.rs."),
        );
        return Ok(1);
    }

    let Some(users) = audience_of(console, &audience, exclude_demo).await? else {
        return Ok(1);
    };
    if users.is_empty() {
        console_output::info(console, "No users found in the database.");
        return Ok(0);
    }

    console_output::info(console, &format!("Found {} user(s).", users.len()));
    if !force {
        let question = format!(
            "About to send '{identifier}' email to {} user(s). Continue?",
            users.len()
        );
        if !console.confirm(question).default(true).await? {
            console_output::info(console, "Cancelled.");
            return Ok(0);
        }
    }

    console_output::info(console, "Queueing update emails...");
    console_output::info(console, &format!("Rate limit: {per_day} emails per day"));
    let marketing = !operational;
    if marketing {
        console_output::info(
            console,
            "Sending as a campaign: anyone with \"Product news and offers\" off will be skipped. Pass --operational for a notice they need regardless.",
        );
    }

    let queued = queue(console, users, &view, &identifier, &subject, per_day, marketing).await?;
    console_output::info(
        console,
        &format!("Successfully queued {queued} update email(s) to the 'emails' queue!"),
    );
    let days = (queued - 1) / per_day + 1;
    if days > 1 {
        console_output::info(
            console,
            &format!("Emails will be sent over {days} day(s) ({per_day} emails per day)"),
        );
    }

    Ok(0)
}

/// One job per user, in batches of `per_day` a day apart. The default batch is SES's daily quota,
/// so an ordinary send goes out at once and the `emails` rate limit paces it.
async fn queue(
    console: &mut Console,
    users: Vec<User>,
    view: &str,
    identifier: &str,
    subject: &str,
    per_day: i64,
    marketing: bool,
) -> laravel::Result<i64> {
    let mut progress = console.progress(users.len() as u64, "")?;
    let mut queued = 0;
    for (index, user) in (0_i64..).zip(users) {
        SendUpdateEmailJob {
            user,
            view_name: view.to_owned(),
            email_identifier: identifier.to_owned(),
            subject: subject.to_owned(),
            marketing,
        }
        .dispatch()
        .delay((index / per_day).days())
        .await?;
        queued += 1;
        progress.advance(1);
    }
    progress.finish("")?;
    console.new_line();

    Ok(queued)
}

/// The users `audience` covers, or none when it can't be resolved safely: an unknown audience, or
/// one the high-tier prices are needed for and can't all be resolved.
async fn audience_of(console: &mut Console, audience: &str, exclude_demo: bool) -> laravel::Result<Option<Vec<User>>> {
    let users = match audience {
        "all" => User::query().filter(User::not_deleted()).get().await?,
        "unsubscribed" | "active-low-price" | "cancelling-low-price" => {
            if audience == "unsubscribed" && !Subscriptions::current().await?.enabled {
                return refuse(
                    console,
                    "Subscriptions are disabled, so every user reads as unsubscribed. Refusing to send.",
                );
            }
            let Some(never_on_the_high_price) = never_on_the_high_price(console).await? else {
                return Ok(None);
            };
            price_increase_audience(audience, never_on_the_high_price).await?
        }
        other => {
            return refuse(
                console,
                &format!(
                    "Unknown --audience '{other}'. Use all, unsubscribed, active-low-price or cancelling-low-price."
                ),
            );
        }
    };

    if !exclude_demo {
        return Ok(Some(users));
    }
    let shared = Accounts::current().await?.shared_account_emails();

    Ok(Some(
        users.into_iter().filter(|user| !shared.contains(&user.email)).collect(),
    ))
}

/// The users of one of the price increase audiences, among those `never_on_the_high_price` lets in:
/// - `unsubscribed`: nothing Stripe can still collect on, no trial running, and no cancelled
///   subscription still running either (`subscribed()`): the subscribe page sends those back to
///   the dashboard, and the `cancelling-low-price` email is the one that fits them.
/// - `active-low-price`: a subscription Stripe still collects on (`collectableSubscription()`).
/// - `cancelling-low-price`: a subscription cancelled but still running.
async fn price_increase_audience(audience: &str, never_on_the_high_price: Condition) -> laravel::Result<Vec<User>> {
    if audience == "cancelling-low-price" {
        let still_running = db::exists(Subscription::query().filter(
            col("subscriptions.user_id").eq(col("users.id"))
                & Subscription::ends_at.is_not_null()
                & Subscription::ends_at.gt(laravel::now().timestamp()),
        ));
        return User::query()
            .filter(never_on_the_high_price & still_running)
            .get()
            .await;
    }

    let users = User::query().filter(never_on_the_high_price).get().await?;
    let subscriptions = default_subscriptions(&users).await?;

    Ok(users
        .into_iter()
        .filter(|user| {
            let subscription = subscriptions.get(&user.id);
            let collectable = subscription.is_some_and(Subscription::is_collectable);
            if audience == "active-low-price" {
                return collectable;
            }
            let running = subscription.is_some_and(Subscription::is_valid);
            !(user.on_generic_trial() || collectable || running)
        })
        .collect())
}

/// Each user's `default` subscription, the latest one, as `subscription('default')` picks it: read
/// in one query rather than one per user.
async fn default_subscriptions(users: &[User]) -> laravel::Result<HashMap<Uuid, Subscription>> {
    let ids: Vec<Uuid> = users.iter().map(|user| user.id).collect();
    let mut latest = HashMap::new();
    if ids.is_empty() {
        return Ok(latest);
    }
    let subscriptions = Subscription::query()
        .filter(Subscription::user_id.is_in(ids) & Subscription::r#type.eq("default"))
        .order_by(Subscription::created_at.desc())
        .get()
        .await?;
    for subscription in subscriptions {
        latest.entry(subscription.user_id).or_insert(subscription);
    }

    Ok(latest)
}

/// Who has had no subscription on a high-tier or a latam price, ever, or none when the high-tier
/// prices can't all be resolved: a short list would let that cohort through.
async fn never_on_the_high_price(console: &mut Console) -> laravel::Result<Option<Condition>> {
    let high_keys = pricing::lookup_keys(pricing::DEFAULT_TIER);
    let high = resolve(&high_keys).await?;
    if high.len() != high_keys.len() {
        return refuse(
            console,
            &format!(
                "Could not resolve every high-tier Stripe price from its lookup key ({}). Refusing to send.",
                high_keys.join(", ")
            ),
        );
    }
    let excluded: Vec<String> = high
        .into_iter()
        .chain(resolve(&pricing::lookup_keys(LATAM_TIER)).await?)
        .collect();
    let on_an_excluded_price = db::exists(
        Subscription::query()
            .filter(col("subscriptions.user_id").eq(col("users.id")) & Subscription::stripe_price.is_in(excluded)),
    );

    Ok(Some(User::not_deleted() & !on_an_excluded_price))
}

/// The price ids behind `keys`, leaving out a key Stripe has no price for.
async fn resolve(keys: &[&str]) -> laravel::Result<Vec<String>> {
    let mut ids = Vec::new();
    for key in keys {
        ids.extend(stripe_prices::price_id(key).await?);
    }

    Ok(ids)
}

fn refuse<T>(console: &mut Console, message: &str) -> laravel::Result<Option<T>> {
    console_output::error(console, message);
    Ok(None)
}

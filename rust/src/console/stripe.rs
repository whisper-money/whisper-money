//! The commands that set up Stripe from what the app charges, and the one that reads back what it
//! brings in.

use laravel::console::{Console, command, escape_markup};
use serde_json::Value;

use super::console_output;
use crate::config::subscriptions::Subscriptions;
use crate::pricing;
use crate::services::stripe::{Stripe, StripeError, borrowed};
use crate::services::subscribed_plan;
use crate::services::subscription_stats;
use crate::support::money::{self, round_half_away};

/// A coupon the app needs in Stripe: this percentage off, `repeating` for some months, `once` or
/// `forever`.
struct Coupon {
    id: String,
    name: String,
    percent_off: i32,
    duration: &'static str,
    months: Option<i32>,
    /// The only product it takes money off, or none for all of them.
    product: Option<String>,
    /// Whether the app prints its terms, so that one with others in Stripe is an error.
    quoted: bool,
}

impl Coupon {
    /// `repeatingCoupon()`: one the app quotes from its own terms.
    fn quoted(id: String, label: &str, percent_off: i32, months: i32) -> Self {
        Self {
            id,
            name: format!("{label} – {percent_off}% off for {months} months"),
            percent_off,
            duration: "repeating",
            months: Some(months),
            product: None,
            quoted: true,
        }
    }

    /// `drifted()`: Stripe holds other terms, so the screen would promise what it doesn't charge.
    fn has_drifted(&self, existing: &Value) -> bool {
        #[allow(clippy::cast_possible_truncation, reason = "a percentage, cut as PHP's cast cuts it")]
        let percent_off = existing["percent_off"].as_f64().unwrap_or_default() as i32;

        percent_off != self.percent_off
            || existing["duration"] != self.duration
            || existing["duration_in_months"].as_i64() != self.months.map(i64::from)
    }

    fn params(&self) -> Vec<(String, String)> {
        let mut params = vec![
            ("id".to_owned(), self.id.clone()),
            ("name".to_owned(), self.name.clone()),
            ("percent_off".to_owned(), self.percent_off.to_string()),
            ("duration".to_owned(), self.duration.to_owned()),
        ];
        if let Some(months) = self.months {
            params.push(("duration_in_months".to_owned(), months.to_string()));
        }
        if let Some(product) = &self.product {
            params.push(("applies_to[products][0]".to_owned(), product.clone()));
        }

        params
    }
}

/// Idempotently create the launch invitation coupons in Stripe
// @parity command:stripe:ensure-launch-coupons
#[command("stripe:ensure-launch-coupons")]
pub async fn ensure_launch_coupons(
    /// Show what would happen without writing to Stripe
    #[arg(long = "dry-run")]
    dry_run: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let stripe = Stripe::new();
    let monthly_price = price_id(&stripe, pricing::MONTHLY).await?;
    let yearly_price = price_id(&stripe, pricing::YEARLY).await?;
    let (Some(monthly_price), Some(yearly_price)) = (monthly_price, yearly_price) else {
        console_output::error(
            console,
            "Unable to resolve monthly/yearly Stripe price IDs. Run `whisper-money stripe:sync-prices` first.",
        );
        return Ok(1);
    };
    let monthly_product = product_of(&stripe, &monthly_price).await?;
    let yearly_product = product_of(&stripe, &yearly_price).await?;

    for coupon in coupons(monthly_product, yearly_product, Subscriptions::current().await?) {
        let id = &coupon.id;
        if let Some(existing) = find_coupon(&stripe, id).await? {
            if coupon.quoted && coupon.has_drifted(&existing) {
                console_output::error(
                    console,
                    &format!(
                        "Coupon `{id}` exists in Stripe with other terms than the config. Coupons cannot be edited: create one under a new id and point the config at it."
                    ),
                );
                return Ok(1);
            }
            console_output::info(console, &format!("✔ Coupon `{id}` already exists."));
            continue;
        }
        if dry_run {
            console.line(format!("[dry-run] Would create coupon `{id}`."));
            continue;
        }
        if let Err(error) = stripe.post("/v1/coupons", &borrowed(&coupon.params())).await {
            console_output::error(console, &format!("Failed creating `{id}`: {error}"));
            return Ok(1);
        }
        console_output::info(console, &format!("+ Created coupon `{id}`."));
    }

    Ok(0)
}

/// Every coupon the app uses. One whose id is cleared in the config is switched off, not created.
fn coupons(monthly_product: String, yearly_product: String, config: Subscriptions) -> Vec<Coupon> {
    let launch = |id: &str, name: &str, percent_off, duration, months, product| Coupon {
        id: id.to_owned(),
        name: name.to_owned(),
        percent_off,
        duration,
        months,
        product,
        quoted: false,
    };
    let mut coupons = vec![
        launch(
            "wm_founder_forever",
            "WM Founder – 100% off forever",
            100,
            "forever",
            None,
            None,
        ),
        launch(
            "wm_earlybird_monthly",
            "WM Early Bird – 2 months free",
            100,
            "repeating",
            Some(2),
            Some(monthly_product),
        ),
        launch(
            "wm_earlybird_yearly",
            "WM Early Bird – 25% off year 1",
            25,
            "once",
            None,
            Some(yearly_product),
        ),
        Coupon::quoted(
            config.retention_coupon,
            "WM Retention",
            pricing::RETENTION_PERCENT_OFF,
            pricing::RETENTION_MONTHS,
        ),
        Coupon::quoted(
            config.second_offer_coupon,
            "WM Second Offer",
            pricing::SECOND_OFFER_PERCENT_OFF,
            pricing::SECOND_OFFER_MONTHS,
        ),
    ];
    coupons.retain(|coupon| !coupon.id.is_empty());

    coupons
}

/// `resolvePriceId()`: the price the plan charges, straight from Stripe.
async fn price_id(stripe: &Stripe, plan: &str) -> Result<Option<String>, StripeError> {
    let key = pricing::lookup_key(plan, pricing::DEFAULT_TIER);
    let params = [("lookup_keys[0]", key), ("limit", "1"), ("expand[0]", "data.product")];
    let prices = stripe.get("/v1/prices", &params).await?;

    Ok(prices["data"][0]["id"].as_str().map(str::to_owned))
}

/// The product a launch coupon is limited to: without one it would take money off everything.
async fn product_of(stripe: &Stripe, price: &str) -> laravel::Result<String> {
    let price = stripe.price(price).await?;

    price["product"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| laravel::Error::msg("Stripe gave a price without its product."))
}

/// `findCoupon()`: none when Stripe refuses the id.
async fn find_coupon(stripe: &Stripe, id: &str) -> Result<Option<Value>, StripeError> {
    match stripe.coupon(id).await {
        Ok(coupon) => Ok(Some(coupon)),
        Err(error) if error.is_invalid_request() => Ok(None),
        Err(error) => Err(error),
    }
}

/// A plan as it must be in Stripe.
struct Price {
    name: String,
    /// In cents whatever the currency: what Stripe is sent, not one of our columns.
    amount: i64,
    billing_period: &'static str,
    lookup_key: &'static str,
}

impl Price {
    fn of(plan: &str, tier: &str, suffix: &str) -> Self {
        #[allow(clippy::cast_possible_truncation, reason = "a price in cents")]
        let amount = round_half_away(pricing::price(plan, tier) * 100.0) as i64;

        Self {
            name: format!("{}{suffix}", pricing::name(plan)),
            amount,
            billing_period: pricing::billing_period(plan),
            lookup_key: pricing::lookup_key(plan, tier),
        }
    }

    /// `priceMatches()`.
    fn matches(&self, existing: &Value, currency: &str) -> bool {
        existing["currency"]
            .as_str()
            .is_some_and(|existing| existing.eq_ignore_ascii_case(currency))
            && existing["unit_amount"].as_i64() == Some(self.amount)
            && existing["recurring"]["interval"] == self.billing_period
    }
}

/// `plansToSync()`: the latam price is offered alongside the default one, so its prices have to exist
/// too.
fn prices() -> Vec<Price> {
    let mut prices = Vec::new();
    for (tier, suffix) in [(pricing::DEFAULT_TIER, ""), (pricing::LATAM_TIER, " (LATAM)")] {
        for plan in pricing::PLANS {
            prices.push(Price::of(plan, tier, suffix));
        }
    }

    prices
}

/// What syncing a price came to.
#[derive(Clone, Copy, PartialEq)]
enum Synced {
    Created,
    Transferred,
    Skipped,
}

/// Create or update Stripe prices from config/subscriptions.php, plus the regional latam tier, using lookup keys
// @parity command:stripe:sync-prices
#[command("stripe:sync-prices")]
pub async fn sync_stripe_prices(
    /// Preview changes without creating anything in Stripe
    #[arg(long = "dry-run")]
    dry_run: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let config = Subscriptions::current().await?;
    if dry_run {
        console_output::info(console, "Running in dry-run mode — no changes will be made to Stripe.");
    }
    console_output::info(console, "Syncing Stripe prices from config...");
    console.new_line();

    let mut synced = Vec::new();
    for price in prices() {
        match sync_price(&price, &config, dry_run, console).await {
            Ok(outcome) => synced.push(outcome),
            Err(error) => {
                console_output::error(console, &format!("    ✗ Stripe API error: {error}"));
                return Ok(1);
            }
        }
    }

    let count = |outcome: Synced| synced.iter().filter(|synced| **synced == outcome).count();
    let (created, transferred, skipped) = (
        count(Synced::Created),
        count(Synced::Transferred),
        count(Synced::Skipped),
    );
    if created + transferred > 0 && !dry_run {
        subscribed_plan::forget_lookup_keys().await?;
    }

    console.new_line();
    let suffix = if dry_run { " (dry-run)" } else { "" };
    console_output::info(
        console,
        &format!("{created} created, {transferred} updated, {skipped} skipped{suffix}."),
    );

    Ok(0)
}

/// `syncPlan()`: creates the price, transfers its lookup key onto a new one when what it charges
/// changed, or leaves it alone.
async fn sync_price(
    price: &Price,
    config: &Subscriptions,
    dry_run: bool,
    console: &mut Console,
) -> Result<Synced, StripeError> {
    let stripe = Stripe::new();
    let lookup_key = price.lookup_key;
    let quote = format!(
        "{}/{}",
        money::format(price.amount, &config.currency),
        price.billing_period
    );
    console.markup(format!("  <options=bold>{}</>", escape_markup(&price.name)));

    let prices = stripe
        .get("/v1/prices", &[("lookup_keys[0]", lookup_key), ("limit", "1")])
        .await?;
    let existing = &prices["data"][0];
    if existing.is_null() {
        step(console, "yellow", "+", "No existing price — creating...");
        if dry_run {
            let message = format!("Would create price '{lookup_key}' at {quote}");
            step(console, "cyan", "[dry-run]", &message);
        } else {
            let id = create_price(&stripe, price, config, false).await?;
            step(console, "green", "✓", &format!("Created {id} ({quote})"));
        }
        return Ok(Synced::Created);
    }

    if price.matches(existing, &config.currency) {
        let id = existing["id"].as_str().unwrap_or_default();
        step(console, "green", "✓", &format!("Already in sync ({id})"));
        return Ok(Synced::Skipped);
    }

    step(
        console,
        "yellow",
        "↻",
        "Price changed — creating new price and transferring lookup key...",
    );
    if dry_run {
        let message = format!("Would create new price and transfer lookup key '{lookup_key}'");
        step(console, "cyan", "[dry-run]", &message);
    } else {
        let id = create_price(&stripe, price, config, true).await?;
        step(console, "green", "✓", &format!("Transferred to {id} ({quote})"));
    }

    Ok(Synced::Transferred)
}

/// `createPrice()`: the new price's id.
async fn create_price(
    stripe: &Stripe,
    price: &Price,
    config: &Subscriptions,
    transfer_lookup_key: bool,
) -> Result<String, StripeError> {
    let created = stripe
        .post(
            "/v1/prices",
            &[
                ("product", &config.pro_product),
                ("unit_amount", &price.amount.to_string()),
                ("currency", &config.currency),
                ("lookup_key", price.lookup_key),
                (
                    "transfer_lookup_key",
                    if transfer_lookup_key { "true" } else { "false" },
                ),
                ("recurring[interval]", price.billing_period),
            ],
        )
        .await?;

    Ok(created["id"].as_str().unwrap_or_default().to_owned())
}

/// A line about the price above it, opened by a mark.
fn step(console: &mut Console, color: &str, mark: &str, message: &str) {
    console.markup(format!("    <fg={color}>{mark}</> {}", escape_markup(message)));
}

/// Show Stripe subscription stats: active/trialing counts and current/projected MRR & ARR
// @parity command:stripe:subscription-stats
#[command("stripe:subscription-stats")]
pub async fn show_subscription_stats(console: &mut Console) -> laravel::Result<u8> {
    let stats = match subscription_stats::collect().await {
        Ok(stats) => stats,
        Err(error) => {
            console_output::error(console, &format!("Stripe API error: {error}"));
            return Ok(1);
        }
    };
    let currencies = stats.by_currency();
    if currencies.is_empty() {
        console_output::warn(console, "No active or trialing subscriptions found.");
        return Ok(0);
    }

    for (currency, (active, trialing)) in currencies {
        let money = |amount: f64| escape_markup(money::format(money::to_minor(amount, currency), currency));
        let projected = active.mrr + trialing.mrr;
        console.new_line();
        console_output::bold(console, &currency.to_uppercase());
        for line in [
            format!(
                "Active subs:    <fg=green>{}</> ({} MRR)",
                active.count,
                money(active.mrr)
            ),
            format!(
                "Trialing subs:  <fg=yellow>{}</> ({} MRR)",
                trialing.count,
                money(trialing.mrr)
            ),
            String::new(),
            format!("Current MRR:    <fg=cyan>{}</>", money(active.mrr)),
            format!("Current ARR:    <fg=cyan>{}</>", money(active.mrr * 12.0)),
            format!("Projected MRR:  <fg=cyan>{}</> (if trialing convert)", money(projected)),
            format!("Projected ARR:  <fg=cyan>{}</>", money(projected * 12.0)),
        ] {
            if line.is_empty() {
                console.new_line();
            } else {
                console.markup(format!("  {line}"));
            }
        }
    }
    console.new_line();

    Ok(0)
}

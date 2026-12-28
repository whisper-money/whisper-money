//! Cashier's `subscriptions` and `subscription_items`: the data model only. The webhooks that keep
//! these rows in step are in [`crate::actions::cashier_webhooks`], and the calls that change a
//! subscription in Stripe in [`crate::actions::subscriptions`].

use laravel::db::Condition;
use laravel::model::{BelongsTo, HasMany, model, update};
use laravel::str::Uuid;
use laravel::time::{Dates, SignedDuration, Timestamp, ToSpan, tz};

use crate::models::concerns::SoftDeletes;
use crate::models::{User, model_date};
use crate::support::dates::now_seconds;

/// The Stripe statuses Cashier compares against.
pub mod stripe_status {
    pub const ACTIVE: &str = "active";
    pub const CANCELED: &str = "canceled";
    pub const INCOMPLETE: &str = "incomplete";
    pub const INCOMPLETE_EXPIRED: &str = "incomplete_expired";
    pub const PAST_DUE: &str = "past_due";
    pub const TRIALING: &str = "trialing";
    pub const UNPAID: &str = "unpaid";

    /// The statuses that turn a subscription off. `past_due` isn't one: the app keeps past-due
    /// subscriptions active (`Cashier::keepPastDueSubscriptionsActive()`).
    pub const INACTIVE: [&str; 3] = [INCOMPLETE, INCOMPLETE_EXPIRED, UNPAID];
}

/// The statuses that leave an invoice Stripe can still put on the card: `User`'s
/// `COLLECTABLE_STRIPE_STATUSES`. An allowlist, so an unknown status never blocks account deletion.
pub const COLLECTABLE_STATUSES: [&str; 5] = [
    stripe_status::ACTIVE,
    stripe_status::TRIALING,
    stripe_status::PAST_DUE,
    stripe_status::UNPAID,
    stripe_status::INCOMPLETE,
];

/// The collectable statuses whose latest invoice was never paid: `UNPAID_STRIPE_STATUSES`.
pub const UNPAID_STATUSES: [&str; 3] = [
    stripe_status::PAST_DUE,
    stripe_status::UNPAID,
    stripe_status::INCOMPLETE,
];

/// The statuses of a subscription still billed for its renewals: `past_due` while Stripe retries one,
/// `active` otherwise.
pub const BILLING_STATUSES: [&str; 2] = [stripe_status::PAST_DUE, stripe_status::ACTIVE];

/// The `stripe_id` prefixes of the subscriptions the seeders make up (demo, press, e2e), which
/// Stripe has never heard of.
pub const SEEDED_PREFIXES: [&str; 3] = ["sub_demo_", "sub_press_", "sub_e2e_"];

/// A row of `subscriptions`: Cashier's subscription, plus the pause window.
///
/// Stripe pauses with `pause_collection`: the subscription stays `active` and the invoices of the
/// paused months are voided, so whether the plan is on right now is read from the window stored
/// here, never from the Stripe status. `pause_resumes_at` is the renewal that ends the pause.
///
/// `switches_to_monthly_at` is the renewal on which a yearly plan moves to the monthly price.
///
/// Cashier eager-loads `items` on every query (`$with`), so PHP's `toArray()` always holds them:
/// load [`Subscription::items`] before serializing one for the wire.
///
/// The app keeps past-due subscriptions active (`Cashier::keepPastDueSubscriptionsActive()`), and
/// incomplete ones count as inactive, Cashier's default: [`Subscription::active`] and
/// [`Subscription::is_active`] follow both ([`stripe_status::INACTIVE`]).
///
/// TODO(D6): Cashier's other query scopes (`incomplete`, `pastDue`, `recurring`, `canceled`,
/// `notCanceled`, `ended`, `onTrial`, `expiredTrial`, `notOnTrial`, `onGracePeriod`,
/// `notOnGracePeriod`) as callers need them; mind that `notOnTrial` and `notOnGracePeriod` `orWhere`
/// without a group.
#[model]
pub struct Subscription {
    pub id: u64,
    pub user_id: Uuid,
    #[serde(rename = "type")]
    pub r#type: String,
    pub stripe_id: String,
    pub stripe_status: String,
    pub stripe_price: Option<String>,
    pub upsell_source: Option<String>,
    pub preselected_plan: Option<String>,
    pub quantity: Option<i32>,
    #[serde(serialize_with = "model_date::serialize")]
    pub trial_ends_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub ends_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub pause_starts_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub pause_resumes_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub switches_to_monthly_at: Option<Timestamp>,
    /// No cast in PHP: it serializes as the database string, `2026-12-09 10:00:00`.
    #[serde(serialize_with = "model_date::serialize_raw")]
    pub refunded_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to(filter = User::not_deleted())]
    pub user: BelongsTo<User>,
    #[has_many]
    pub items: HasMany<SubscriptionItem>,
}

impl Subscription {
    /// How long before the renewal that ends a pause Stripe collects again.
    pub const STRIPE_RESUME_AHEAD_MINUTES: i64 = 60;

    /// Whether a seeder made the subscription up (demo, press, e2e): Stripe has never heard of it.
    #[must_use]
    pub fn is_seeded(&self) -> bool {
        SEEDED_PREFIXES.iter().any(|prefix| self.stripe_id.starts_with(prefix))
    }

    /// Records a cancellation that takes effect now, without telling Stripe: Cashier's
    /// `markAsCanceled()`.
    ///
    /// # Errors
    ///
    /// Fails when the row can't be written.
    pub async fn mark_as_canceled(&mut self) -> laravel::Result<()> {
        update!(self {
            stripe_status: stripe_status::CANCELED,
            // Never a moment ahead, or the plan would still be on its grace period.
            ends_at: now_seconds()?,
        })
        .await
    }

    /// `valid()`: active, on trial or on its grace period.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.is_active() || self.on_trial() || self.on_grace_period()
    }

    /// `active()`: not ended, and in none of the statuses that turn a subscription off.
    #[must_use]
    pub fn is_active(&self) -> bool {
        !self.has_ended() && !stripe_status::INACTIVE.contains(&self.stripe_status.as_str())
    }

    /// `scopeActive`.
    #[must_use]
    pub fn active() -> Condition {
        (Self::ends_at.is_null() | Self::grace_period_condition())
            & Self::stripe_status.is_not_in(stripe_status::INACTIVE)
    }

    #[must_use]
    pub fn is_incomplete(&self) -> bool {
        self.stripe_status == stripe_status::INCOMPLETE
    }

    #[must_use]
    pub fn is_past_due(&self) -> bool {
        self.stripe_status == stripe_status::PAST_DUE
    }

    /// `hasIncompletePayment()`: its last invoice waits on the user.
    #[must_use]
    pub fn has_incomplete_payment(&self) -> bool {
        self.is_past_due() || self.is_incomplete()
    }

    /// Whether Stripe can still collect on it, whatever its payment state: not cancelled, in one
    /// of [`COLLECTABLE_STATUSES`]. What `collectableSubscription()` keeps.
    #[must_use]
    pub fn is_collectable(&self) -> bool {
        !self.is_canceled() && COLLECTABLE_STATUSES.contains(&self.stripe_status.as_str())
    }

    /// `canceled()`: an end is set, whether it has come or not.
    #[must_use]
    pub const fn is_canceled(&self) -> bool {
        self.ends_at.is_some()
    }

    /// `ended()`: canceled and past its grace period.
    #[must_use]
    pub fn has_ended(&self) -> bool {
        self.is_canceled() && !self.on_grace_period()
    }

    /// `recurring()`: neither on trial nor canceled.
    #[must_use]
    pub fn is_recurring(&self) -> bool {
        !self.on_trial() && !self.is_canceled()
    }

    #[must_use]
    pub fn on_trial(&self) -> bool {
        self.trial_ends_at.is_some_and(|ends| ends.is_future())
    }

    #[must_use]
    pub fn has_expired_trial(&self) -> bool {
        self.trial_ends_at.is_some_and(|ends| ends.is_past())
    }

    /// Canceled, with the end still to come.
    #[must_use]
    pub fn on_grace_period(&self) -> bool {
        self.ends_at.is_some_and(|ends| ends.is_future())
    }

    fn grace_period_condition() -> Condition {
        Self::ends_at.gt(laravel::now().timestamp())
    }

    /// Whether the subscription is inside its paused window right now: the pause has started and
    /// not yet resumed. A pause with no end lasts until it is lifted.
    #[must_use]
    pub fn is_paused(&self) -> bool {
        self.pause_starts_at.is_some_and(|starts| starts.is_past())
            && self.pause_resumes_at.is_none_or(|resumes| resumes.is_future())
    }

    /// Whether the plan is on right now: valid, and outside its paused window.
    #[must_use]
    pub fn grants_plan(&self) -> bool {
        self.is_valid() && !self.is_paused()
    }

    /// Whether the user paid, canceled, and the paid period is over: what `hasCanceledSubscription()`
    /// asks of it.
    #[must_use]
    pub fn has_lapsed(&self) -> bool {
        self.stripe_status == stripe_status::CANCELED && self.has_ended()
    }

    /// Whether a pause is set and still to come: the user keeps the plan until it starts.
    #[must_use]
    pub fn has_scheduled_pause(&self) -> bool {
        self.pause_starts_at.is_some_and(|starts| starts.is_future())
    }

    /// Whether a pause is set at all, running or still to come.
    #[must_use]
    pub fn has_pause(&self) -> bool {
        self.is_paused() || self.has_scheduled_pause()
    }

    /// Whether a switch to monthly is on record: still to come, or in its first monthly month, when its
    /// schedule is still attached and Stripe refuses some changes to the subscription.
    #[must_use]
    pub const fn has_monthly_switch(&self) -> bool {
        self.switches_to_monthly_at.is_some()
    }

    /// Whether the plan is set to move from yearly to monthly at a renewal still to come.
    #[must_use]
    pub fn has_scheduled_monthly_switch(&self) -> bool {
        self.switches_to_monthly_at.is_some_and(|switches| switches.is_future())
    }

    /// The renewal a pause of `months` months starting at `starts_at` ends on, the way Stripe bills
    /// a monthly plan: on the billing anchor's day of the month (the last day of a shorter month)
    /// and at its time, in UTC. A plan anchored on the 31st renews on March 31, not March 28.
    ///
    /// # Panics
    ///
    /// When the result falls outside the dates a `Timestamp` can hold.
    #[must_use]
    pub fn renewal_after(starts_at: Timestamp, months: i64, billing_anchor: Option<Timestamp>) -> Timestamp {
        let anchor = billing_anchor
            .unwrap_or(starts_at)
            .to_zoned_datetime(tz::TimeZone::UTC)
            .datetime();
        let month = starts_at
            .to_zoned_datetime(tz::TimeZone::UTC)
            .date()
            .first_of_month()
            .checked_add(months.months())
            .expect("the renewal stays within the supported range");
        let day = anchor.day().min(month.days_in_month());

        month
            .with()
            .day(day)
            .build()
            .expect("a day of the month exists")
            .at(anchor.hour(), anchor.minute(), anchor.second(), 0)
            .to_zoned_datetime(tz::TimeZone::UTC)
            .expect("a UTC time exists")
            .timestamp()
    }

    /// The `resumes_at` Stripe is given for a pause ending on `renewal`.
    #[must_use]
    pub fn stripe_resumes_at(renewal: Timestamp) -> Timestamp {
        renewal - SignedDuration::from_mins(Self::STRIPE_RESUME_AHEAD_MINUTES)
    }
}

/// A row of `subscription_items`: one price of a subscription.
#[model]
pub struct SubscriptionItem {
    pub id: u64,
    pub subscription_id: u64,
    pub stripe_id: String,
    pub stripe_product: String,
    pub stripe_price: String,
    pub meter_id: Option<String>,
    pub quantity: Option<i32>,
    pub meter_event_name: Option<String>,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub subscription: BelongsTo<Subscription>,
}

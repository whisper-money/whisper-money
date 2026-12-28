//! What the cancel flow can offer a subscriber, and for which reason:
//! `App\Services\Subscriptions\CancellationOffers`.
//!
//! The server decides, not the page: whether the discount is still available is a fact about the user
//! (it is offered once, ever) and about their subscription in Stripe (it must not replace a discount
//! they already have), and the yearly price depends on the tier they pay.

use laravel::time::{Dates, Timestamp, ToSpan, tz};
use serde_json::{Value, json};
use tokio::sync::OnceCell;

use crate::actions::subscriptions::{TRIAL_EXTENSION_DAYS, can_extend_trial, extended_trial_end, report_stripe_error};
use crate::config::subscriptions::Subscriptions;
use crate::enums::{CancellationOffer, CancellationReason};
use crate::http::handlers::is_empty_value;
use crate::models::{Subscription, User, model_date};
use crate::pricing::{self, MONTHLY, YEARLY};
use crate::services::stripe::Stripe;
use crate::services::stripe_subscription::timestamp;
use crate::services::subscribed_plan;
use crate::support::dates;
use crate::support::money::{json_float, round_half_away_to};

/// The pause lengths offered, in months; the flow picks the first.
pub const PAUSE_MONTHS: [i64; 3] = [1, 2, 3];

/// The subscription the cancel flow works on: the user's own `default` one, running (trial, paid or
/// paused), not already set to cancel, not waiting on a payment, and one Stripe knows.
///
/// # Errors
///
/// Fails when the subscription or a setting can't be read.
pub async fn cancellable_subscription(user: &User) -> laravel::Result<Option<Subscription>> {
    match user.default_subscription().await? {
        Some(subscription) if subscribed_plan::takes_changes(user, &subscription).await? => Ok(Some(subscription)),
        _ => Ok(None),
    }
}

/// The user's own `default` subscription when it is a trial set to cancel at its end that may still be
/// extended: `CanceledTrialExtension`, the opposite of what the cancel flow extends. Only what is stored
/// here is checked, so the email and the page that offer it never ask Stripe.
///
/// # Errors
///
/// Fails when the subscription or a setting can't be read.
pub async fn extendable_canceled_trial(user: &User) -> laravel::Result<Option<Subscription>> {
    match user.default_subscription().await? {
        Some(subscription)
            if subscription.on_grace_period()
                && !subscription.has_incomplete_payment()
                && can_extend_trial(user, &subscription).await? =>
        {
            Ok(Some(subscription))
        }
        _ => Ok(None),
    }
}

/// A switch to monthly still to come, as the billing page shows it: the renewal it happens on, and the
/// monthly price of the tier (null when it is unknown): `scheduledMonthlySwitch()`.
///
/// # Errors
///
/// Fails when the cache or a setting can't be read.
pub async fn scheduled_monthly_switch(user: &User, subscription: &Subscription) -> laravel::Result<Option<Value>> {
    let Some(switches_at) = subscription.switches_to_monthly_at.filter(Timestamp::is_future) else {
        return Ok(None);
    };
    if subscription.on_grace_period() {
        return Ok(None);
    }
    let yearly = subscribed_plan::tier_and_plan(user, subscription)
        .await?
        .filter(|(_, plan)| *plan == YEARLY);

    Ok(Some(json!({
        "switchesAt": model_date::iso8601(switches_at),
        "price": yearly.map(|(tier, _)| json_float(pricing::price(MONTHLY, tier))),
    })))
}

/// The offers one request makes a user on their subscription, which Stripe is asked about once.
pub struct CancellationOffers<'a> {
    user: &'a User,
    subscription: &'a Subscription,
    in_stripe: OnceCell<Option<Value>>,
}

impl<'a> CancellationOffers<'a> {
    #[must_use]
    pub fn new(user: &'a User, subscription: &'a Subscription) -> Self {
        Self {
            user,
            subscription,
            in_stripe: OnceCell::new(),
        }
    }

    /// The offers for a reason, in the order the flow shows them: one matched to it, and at most one
    /// to fall back on.
    ///
    /// # Errors
    ///
    /// Fails when the cache or a setting can't be read. A Stripe that can't be asked is reported, and
    /// what it would have to confirm isn't offered.
    pub async fn matching(&self, reason: CancellationReason) -> laravel::Result<Vec<Value>> {
        // With a pause set, Stripe voids every invoice until it ends: the yearly switch would hand out
        // a free year, and a discount would be spent on voided months. With a switch to monthly on record a
        // schedule manages the subscription: Stripe refuses some changes, and it would undo others.
        if self.subscription.has_pause() || self.subscription.has_monthly_switch() {
            return Ok(Vec::new());
        }

        Ok(match reason {
            CancellationReason::TooExpensive => {
                let coupon = self.retention_coupon().await?;
                coupon.into_iter().chain(self.switch_to_yearly().await?).collect()
            }
            CancellationReason::MissingFeature
            | CancellationReason::BankConnectionProblems
            | CancellationReason::TooComplex => vec![json!({ "offer": CancellationOffer::Support })],
            // A trial gets more time, a paid monthly plan a pause, a paid yearly one the way out of
            // another year: at most one of the three applies.
            CancellationReason::NotUsingEnough => {
                let extension = self.trial_extension().await?;
                let pause = self.pause().await?;
                let monthly = self.switch_to_monthly().await?;
                extension.into_iter().chain(pause).chain(monthly).collect()
            }
            // Not something an offer answers: straight on to the confirmation.
            CancellationReason::JustTrying
            | CancellationReason::SwitchingApp
            | CancellationReason::DontTrustBank
            | CancellationReason::Other => Vec::new(),
        })
    }

    /// The discount, with what it saves on the invoices its months cover. They count from the day it
    /// is applied, so a trial's first charge falls inside them but a yearly plan's next renewal
    /// usually doesn't.
    ///
    /// None once the user has had it, on an unknown plan, when it would be spent on no invoice, and
    /// when it would replace a discount the subscription already has.
    ///
    /// # Errors
    ///
    /// As [`matching`](Self::matching).
    pub async fn retention_coupon(&self) -> laravel::Result<Option<Value>> {
        let plan = subscribed_plan::tier_and_plan(self.user, self.subscription).await?;
        let coupon = Subscriptions::current().await?.retention_coupon;
        let Some((tier, plan)) = plan else {
            return Ok(None);
        };
        if self.user.retention_coupon_redeemed_at.is_some() || coupon.trim().is_empty() || self.has_discount().await? {
            return Ok(None);
        }

        let (percent_off, months) = (pricing::RETENTION_PERCENT_OFF, pricing::RETENTION_MONTHS);
        let invoices = self.invoices_within(plan, months).await?;
        if invoices == 0 {
            return Ok(None);
        }

        Ok(Some(json!({
            "offer": CancellationOffer::RetentionCoupon,
            "percentOff": percent_off,
            "months": months,
            "savedAmount": json_float(round_half_away_to(pricing::price(plan, tier) * f64::from(percent_off) / 100.0 * f64::from(invoices), 2)),
        })))
    }

    /// More trial for someone who hasn't used the app enough to judge it, with the day it would end.
    ///
    /// None once the user has had it, outside a trial, with a pause set, and with a discount, whose
    /// months a later first charge would spend on nothing.
    ///
    /// # Errors
    ///
    /// As [`matching`](Self::matching).
    pub async fn trial_extension(&self) -> laravel::Result<Option<Value>> {
        let Some(trial_ends_at) = self.subscription.trial_ends_at else {
            return Ok(None);
        };
        if !can_extend_trial(self.user, self.subscription).await? || !self.is_plain_in_stripe().await? {
            return Ok(None);
        }

        Ok(Some(json!({
            "offer": CancellationOffer::ExtendTrial,
            "days": TRIAL_EXTENSION_DAYS,
            "trialEndsAt": model_date::iso8601(extended_trial_end(trial_ends_at)),
        })))
    }

    /// A pause from the end of the period already paid for, with the day each length would resume on
    /// and the price it resumes at.
    ///
    /// # Errors
    ///
    /// As [`matching`](Self::matching).
    pub async fn pause(&self) -> laravel::Result<Option<Value>> {
        let Some(starts_at) = self.pause_starts_at().await? else {
            return Ok(None);
        };
        let Some((tier, plan)) = subscribed_plan::tier_and_plan(self.user, self.subscription).await? else {
            return Ok(None);
        };

        let mut options = Vec::new();
        for months in PAUSE_MONTHS {
            options.push(json!({
                "months": months,
                "resumesAt": model_date::iso8601(self.pause_resumes_at(starts_at, months).await?),
            }));
        }

        Ok(Some(json!({
            "offer": CancellationOffer::Pause,
            "startsAt": model_date::iso8601(starts_at),
            "price": json_float(pricing::price(plan, tier)),
            "options": options,
        })))
    }

    /// When a pause would start: the end of the period the user has paid for. None when there is
    /// nothing to pause:
    ///
    /// - a trial has paid for nothing yet;
    /// - a yearly plan would skip a whole year's invoice for a pause of months;
    /// - a pause is already set, here or in Stripe;
    /// - the subscription has a discount, whose months a pause would spend on voided invoices;
    /// - Stripe can't tell when the period ends, or the plan is unknown.
    ///
    /// # Errors
    ///
    /// As [`matching`](Self::matching).
    pub async fn pause_starts_at(&self) -> laravel::Result<Option<Timestamp>> {
        if self.subscription.on_trial() || self.subscription.has_pause() {
            return Ok(None);
        }
        let plan = subscribed_plan::tier_and_plan(self.user, self.subscription).await?;
        if plan.is_none_or(|(_, plan)| plan != MONTHLY) || !self.is_plain_in_stripe().await? {
            return Ok(None);
        }

        Ok(self.next_charge_at().await?.filter(|starts_at| starts_at.is_future()))
    }

    /// The renewal a pause of `months` months from `starts_at` ends on, on Stripe's billing anchor.
    ///
    /// # Errors
    ///
    /// As [`matching`](Self::matching).
    pub async fn pause_resumes_at(&self, starts_at: Timestamp, months: i64) -> laravel::Result<Timestamp> {
        let anchor = self
            .in_stripe()
            .await?
            .and_then(|subscription| timestamp(&subscription["billing_cycle_anchor"]));

        Ok(Subscription::renewal_after(starts_at, months, anchor))
    }

    /// The move to the yearly plan, with what a year of it saves over twelve months.
    async fn switch_to_yearly(&self) -> laravel::Result<Option<Value>> {
        let Some(tier) = self.yearly_tier().await? else {
            return Ok(None);
        };
        let price = pricing::price(YEARLY, tier);

        Ok(Some(json!({
            "offer": CancellationOffer::SwitchToYearly,
            "price": json_float(price),
            "savings": json_float(round_half_away_to(pricing::price(MONTHLY, tier) * 12.0 - price, 2)),
        })))
    }

    /// The tier whose yearly plan a monthly subscriber can move to, the one they pay: latam stays
    /// latam, a legacy price moves to that tier's yearly. None when the subscription isn't monthly,
    /// its tier is unknown, it has a discount (the swap would charge a full year against what they
    /// pay now), or a year there wouldn't cost less: `yearlyPlanFor()`.
    ///
    /// # Errors
    ///
    /// As [`matching`](Self::matching).
    pub async fn yearly_tier(&self) -> laravel::Result<Option<&'static str>> {
        let Some((tier, MONTHLY)) = subscribed_plan::tier_and_plan(self.user, self.subscription).await? else {
            return Ok(None);
        };
        if self.has_discount().await? {
            return Ok(None);
        }

        Ok((pricing::price(YEARLY, tier) < pricing::price(MONTHLY, tier) * 12.0).then_some(tier))
    }

    /// The move from the yearly plan to the monthly one at the next renewal, for someone who isn't using
    /// the app enough to commit to another year.
    async fn switch_to_monthly(&self) -> laravel::Result<Option<Value>> {
        let Some((tier, switches_at)) = self.monthly_switch().await? else {
            return Ok(None);
        };

        Ok(Some(json!({
            "offer": CancellationOffer::SwitchToMonthly,
            "switchesAt": model_date::iso8601(switches_at),
            "price": json_float(pricing::price(MONTHLY, tier)),
            "yearlyPrice": json_float(pricing::price(YEARLY, tier)),
        })))
    }

    /// The tier whose monthly plan a paid yearly subscriber can move to, the one they pay, and the renewal
    /// it would happen on: `monthlyPlanFor()`. None when there is no honest switch to schedule:
    ///
    /// - a trial has paid for nothing yet;
    /// - the subscription isn't yearly, or its tier is unknown;
    /// - a pause or a switch is already set, here or in Stripe;
    /// - the subscription has a discount, which the schedule's next phase wouldn't carry over;
    /// - Stripe can't tell when it renews, or that has passed.
    ///
    /// # Errors
    ///
    /// As [`matching`](Self::matching).
    pub async fn monthly_switch(&self) -> laravel::Result<Option<(&'static str, Timestamp)>> {
        if self.subscription.on_trial() || self.subscription.has_pause() || self.subscription.has_monthly_switch() {
            return Ok(None);
        }
        let Some((tier, YEARLY)) = subscribed_plan::tier_and_plan(self.user, self.subscription).await? else {
            return Ok(None);
        };
        if !self.is_plain_in_stripe().await? {
            return Ok(None);
        }

        Ok(self
            .next_charge_at()
            .await?
            .filter(|renewal| renewal.is_future())
            .map(|renewal| (tier, renewal)))
    }

    /// The day the plan would stop if cancelled now: today inside a pause, else the trial's end or the
    /// paid period's. None when Stripe can't say.
    ///
    /// # Errors
    ///
    /// Fails when Stripe's answer can't be kept.
    pub async fn ends_at(&self) -> laravel::Result<Option<Timestamp>> {
        if self.subscription.is_paused() {
            return Ok(Some(laravel::now().timestamp()));
        }

        self.next_charge_at().await
    }

    /// The next invoice: the trial end for a trial, the end of the paid period otherwise.
    async fn next_charge_at(&self) -> laravel::Result<Option<Timestamp>> {
        if self.subscription.on_trial() {
            return Ok(self.subscription.trial_ends_at);
        }

        Ok(self
            .in_stripe()
            .await?
            .and_then(|subscription| timestamp(&subscription["items"]["data"][0]["current_period_end"])))
    }

    /// How many invoices fall in the next `months` months: the next charge, then one every billing
    /// period.
    async fn invoices_within(&self, plan: &str, months: i32) -> laravel::Result<i32> {
        let Some(charge) = self.next_charge_at().await? else {
            return Ok(0);
        };
        let now = laravel::now()
            .timestamp()
            .to_zoned_datetime(tz::TimeZone::UTC)
            .datetime();
        let until = dates::add_months_overflowing(now.date(), months).to_datetime(now.time());
        let every = if plan == YEARLY { 12.months() } else { 1.month() };

        let mut charge = charge.to_zoned_datetime(tz::TimeZone::UTC).datetime();
        let mut invoices = 0;
        while charge <= until {
            invoices += 1;
            charge = charge.checked_add(every)?;
        }

        Ok(invoices)
    }

    /// Whether Stripe has no pause, no discount and no schedule on the subscription, which would put its
    /// own phases back over a change. Unknown counts as having one: an offer that can't be checked isn't
    /// made.
    async fn is_plain_in_stripe(&self) -> laravel::Result<bool> {
        Ok(self.in_stripe().await?.is_some_and(|subscription| {
            ["pause_collection", "schedule", "discounts"]
                .iter()
                .all(|field| is_empty_value(&subscription[*field]))
        }))
    }

    /// Applying the coupon replaces every discount, and a founder's 100% off forever must never be
    /// traded for 30%. Unknown counts as having one.
    async fn has_discount(&self) -> laravel::Result<bool> {
        Ok(self
            .in_stripe()
            .await?
            .is_none_or(|subscription| !is_empty_value(&subscription["discounts"])))
    }

    async fn in_stripe(&self) -> laravel::Result<Option<&Value>> {
        let subscription = self
            .in_stripe
            .get_or_try_init(
                async || match Stripe::new().subscription(&self.subscription.stripe_id, &[]).await {
                    Ok(subscription) => Ok(Some(subscription)),
                    Err(error) => report_stripe_error(error.into()).map(|()| None),
                },
            )
            .await?;

        Ok(subscription.as_ref())
    }
}

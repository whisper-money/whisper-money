<?php

namespace App\Services\Subscriptions;

use App\Actions\Subscription\ExtendTrial;
use App\Enums\CancellationOffer;
use App\Enums\CancellationReason;
use App\Models\Subscription;
use App\Models\User;
use App\Support\PriceTiers;
use Carbon\CarbonImmutable;
use Carbon\CarbonInterface;
use Illuminate\Support\Carbon;
use Stripe\Exception\ApiErrorException;
use Stripe\Subscription as StripeSubscription;

/**
 * What the cancel flow can offer a subscriber, and for which reason.
 *
 * The server decides, not the page: whether the retention discount is still
 * available is a fact about this user (it is offered once, ever) and about
 * their subscription in Stripe (it must not replace a discount they already
 * have), and the yearly price depends on the tier they pay.
 *
 * One reason-matched offer, and at most one fallback after it. The flow always
 * lets the user carry on cancelling past both.
 */
class CancellationOffers
{
    private const MONTHS_PER_YEAR = 12;

    /** The pause lengths offered, in months; the flow picks the first. */
    public const PAUSE_MONTHS = [1, 2, 3];

    /** How many months one invoice of each billing period covers. */
    private const MONTHS_PER_INVOICE = ['month' => 1, 'year' => self::MONTHS_PER_YEAR];

    /** @var array<string, ?StripeSubscription> */
    private array $stripeSubscriptions = [];

    public function __construct(
        private SubscribedPlan $subscribedPlan,
        private ExtendTrial $extendTrial,
    ) {}

    /**
     * The subscription the cancel flow works on: the user's own `default` one,
     * running (trial, paid or paused), not already set to cancel, not waiting
     * on a payment, and real — a seeded subscription never reaches Stripe.
     */
    public function cancellableSubscription(User $user): ?Subscription
    {
        $subscription = $user->subscription('default');

        if (
            ! $subscription instanceof Subscription
            || $user->cannotUseStripe()
            || ! $subscription->valid()
            || $subscription->onGracePeriod()
            || $subscription->hasIncompletePayment()
        ) {
            return null;
        }

        return $subscription;
    }

    /**
     * The offers for a reason, in the order the flow shows them.
     *
     * @return list<array<string, mixed>>
     */
    public function offersFor(User $user, Subscription $subscription, CancellationReason $reason): array
    {
        // With a pause set, Stripe voids every invoice until it ends: the
        // yearly switch would hand out a free year, and a discount would be
        // spent on voided months. With a switch to monthly on record, a
        // schedule manages the subscription: Stripe refuses some changes and
        // the schedule would undo others. Nothing to offer but the cancellation.
        if ($subscription->hasPause() || $subscription->hasMonthlySwitch()) {
            return [];
        }

        $offers = match ($reason) {
            CancellationReason::TooExpensive => [
                $this->retentionCoupon($user, $subscription),
                $this->switchToYearly($user, $subscription),
            ],
            CancellationReason::MissingFeature,
            CancellationReason::BankConnectionProblems,
            CancellationReason::TooComplex => [['offer' => CancellationOffer::Support]],
            // A trial gets more time, a paid monthly plan a pause, a paid
            // yearly plan the way out of another committed year: at most one
            // of the three applies. No fallback after it: the free plan cannot
            // be offered to someone still paying, and the confirm step
            // already says their data stays.
            CancellationReason::NotUsingEnough => [
                $this->extendTrial($user, $subscription),
                $this->pause($user, $subscription),
                $this->switchToMonthly($user, $subscription),
            ],
            // Not something an offer answers: straight on to the confirmation.
            default => [],
        };

        return array_values(array_filter($offers));
    }

    /**
     * The retention discount, with the saving spelled out: the percentage off
     * every invoice its months cover. A repeating coupon counts its months
     * from the day it is applied, so a trial's first charge falls inside them
     * but a paid yearly plan's next renewal usually does not.
     *
     * Null once the user has had it, when the plan is unknown (so the saving
     * cannot be quoted), when no invoice falls inside the discount's months
     * (it would be spent on nothing), and when the subscription already
     * carries a discount the coupon would replace.
     *
     * @return array{offer: CancellationOffer, percentOff: int, months: int, savedAmount: float}|null
     */
    public function retentionCoupon(User $user, Subscription $subscription): ?array
    {
        $plan = $this->subscribedPlan->for($user, $subscription);

        if (
            $user->retention_coupon_redeemed_at !== null
            || blank(config('subscriptions.retention_coupon.id'))
            || $plan === null
            || $this->hasDiscount($subscription)
        ) {
            return null;
        }

        $percentOff = (int) config('subscriptions.retention_coupon.percent_off');
        $months = (int) config('subscriptions.retention_coupon.duration_in_months');
        $invoices = $this->invoicesWithin($subscription, $plan['billing_period'], now()->addMonths($months));

        if ($invoices === 0) {
            return null;
        }

        return [
            'offer' => CancellationOffer::RetentionCoupon,
            'percentOff' => $percentOff,
            'months' => $months,
            'savedAmount' => round($plan['price'] * $percentOff / 100 * $invoices, 2),
        ];
    }

    /**
     * Two more weeks of trial, for someone on a trial who has not used the
     * app enough to judge it, with the day the trial would then end.
     *
     * Null once the user has had an extension, outside a trial, with a pause
     * set (here or in Stripe), and when the subscription carries a discount:
     * a repeating coupon's months run from the day it was applied, so a later
     * first charge would spend them on nothing. Unknown counts as a discount.
     *
     * @return array{offer: CancellationOffer, days: int, trialEndsAt: string}|null
     */
    public function extendTrial(User $user, Subscription $subscription): ?array
    {
        if (! $this->extendTrial->isAvailable($user, $subscription)) {
            return null;
        }

        if (! $this->isPlainInStripe($subscription)) {
            return null;
        }

        return [
            'offer' => CancellationOffer::ExtendTrial,
            'days' => ExtendTrial::DAYS,
            'trialEndsAt' => $this->extendTrial->extendedTrialEndsAt($subscription)->toIso8601String(),
        ];
    }

    /**
     * A pause of a few months, starting when the period already paid for
     * ends, with the day each length would resume on and the price it
     * resumes at. Null when `pauseStartsAt()` says there is none to offer.
     *
     * @return array{offer: CancellationOffer, startsAt: string, price: float, options: list<array{months: int, resumesAt: string}>}|null
     */
    public function pause(User $user, Subscription $subscription): ?array
    {
        $startsAt = $this->pauseStartsAt($user, $subscription);
        $plan = $this->subscribedPlan->for($user, $subscription);

        if ($startsAt === null || $plan === null) {
            return null;
        }

        return [
            'offer' => CancellationOffer::Pause,
            'startsAt' => $startsAt->toIso8601String(),
            'price' => (float) $plan['price'],
            'options' => array_map(fn (int $months): array => [
                'months' => $months,
                'resumesAt' => $this->pauseResumesAt($subscription, $startsAt, $months)->toIso8601String(),
            ], self::PAUSE_MONTHS),
        ];
    }

    /**
     * When a pause would start: the end of the period the user has paid for.
     * Null when there is nothing to pause:
     *
     * - a trial has paid for nothing yet (cancelling it already costs nothing);
     * - a yearly plan would skip a whole year's invoice for a pause of months,
     *   because a voided renewal is not billed again until the next one;
     * - a pause is already set, here or in Stripe;
     * - the subscription carries a discount: its months run on the calendar,
     *   so a pause would spend them on voided invoices, and the price the
     *   pause resumes at is not the one we would quote;
     * - Stripe cannot tell us the period end, or the plan is unknown.
     */
    public function pauseStartsAt(User $user, Subscription $subscription): ?CarbonInterface
    {
        if (
            $subscription->onTrial()
            || $subscription->hasPause()
            || ($this->subscribedPlan->for($user, $subscription)['billing_period'] ?? null) !== 'month'
        ) {
            return null;
        }

        if (! $this->isPlainInStripe($subscription)) {
            return null;
        }

        $startsAt = $this->nextChargeAt($subscription);

        return $startsAt !== null && $startsAt->isFuture() ? $startsAt : null;
    }

    /**
     * The renewal a pause of so many months from `$startsAt` ends on, on
     * Stripe's billing anchor day (see `Subscription::renewalAfter()`).
     */
    public function pauseResumesAt(Subscription $subscription, CarbonInterface $startsAt, int $months): CarbonImmutable
    {
        $anchor = $this->stripeSubscription($subscription)?->billing_cycle_anchor;

        return Subscription::renewalAfter($startsAt, $months, is_int($anchor) ? Carbon::createFromTimestamp($anchor) : null);
    }

    /**
     * The move to the yearly plan, for a monthly subscriber, with what a year
     * of it saves over twelve months of the monthly price.
     *
     * @return array{offer: CancellationOffer, price: float, savings: float}|null
     */
    public function switchToYearly(User $user, Subscription $subscription): ?array
    {
        $yearly = $this->yearlyPlanFor($user, $subscription);
        $monthly = $this->subscribedPlan->for($user, $subscription);

        if ($yearly === null || $monthly === null) {
            return null;
        }

        $price = (float) $yearly['price'];

        return [
            'offer' => CancellationOffer::SwitchToYearly,
            'price' => $price,
            'savings' => round($monthly['price'] * self::MONTHS_PER_YEAR - $price, 2),
        ];
    }

    /**
     * The yearly plan of the tier a monthly subscriber pays — latam stays
     * latam, a legacy price moves to that tier's yearly — or null when the
     * subscription is not monthly, its tier is unknown, it already carries a
     * discount, or a year there would not cost less than twelve months.
     *
     * @return array<string, mixed>|null
     */
    public function yearlyPlanFor(User $user, Subscription $subscription): ?array
    {
        // A discounted plan's list-price saving would be a lie, and the swap
        // would charge a full year against what they pay now.
        $plans = $this->otherPeriodOfTier($user, $subscription, 'month', 'yearly');

        if ($plans === null || $this->hasDiscount($subscription)) {
            return null;
        }

        [$monthly, $yearly] = $plans;

        return (float) $yearly['price'] < $monthly['price'] * self::MONTHS_PER_YEAR ? $yearly : null;
    }

    /**
     * The move from the yearly plan to the monthly one at the next renewal,
     * for a yearly subscriber who is not using the app enough to commit to
     * another year: the year already paid for runs out as it is, and from that
     * renewal they pay the monthly price, which they can stop any month.
     *
     * @return array{offer: CancellationOffer, switchesAt: string, price: float, yearlyPrice: float}|null
     */
    public function switchToMonthly(User $user, Subscription $subscription): ?array
    {
        $monthly = $this->monthlyPlanFor($user, $subscription);
        $switchesAt = $monthly === null ? null : $this->nextChargeAt($subscription);
        $yearly = $this->subscribedPlan->for($user, $subscription);

        if ($monthly === null || $switchesAt === null || $yearly === null) {
            return null;
        }

        return [
            'offer' => CancellationOffer::SwitchToMonthly,
            'switchesAt' => $switchesAt->toIso8601String(),
            'price' => (float) $monthly['price'],
            'yearlyPrice' => (float) $yearly['price'],
        ];
    }

    /**
     * The monthly plan of the tier a paid yearly subscriber pays, or null when
     * there is no honest switch to schedule:
     *
     * - a trial has paid for nothing yet, and cancelling it already costs nothing;
     * - the subscription is not yearly, or its tier is unknown;
     * - a pause or a switch is already set, here or in Stripe (a pause
     *   voids the renewal the switch would happen on, and a subscription
     *   schedule already attached is one we did not build);
     * - the subscription carries a discount: a schedule's next phase does not
     *   carry it over by itself, and the monthly price we would quote is not
     *   the one they would pay;
     * - Stripe cannot tell us the renewal, or it has already passed.
     *
     * @return array<string, mixed>|null
     */
    public function monthlyPlanFor(User $user, Subscription $subscription): ?array
    {
        if ($subscription->onTrial() || $subscription->hasPause() || $subscription->hasMonthlySwitch()) {
            return null;
        }

        $plans = $this->otherPeriodOfTier($user, $subscription, 'year', 'monthly');

        if ($plans === null || ! $this->isPlainInStripe($subscription)) {
            return null;
        }

        $renewal = $this->nextChargeAt($subscription);

        return $renewal !== null && $renewal->isFuture() ? $plans[1] : null;
    }

    /**
     * A switch to monthly still to come, the way the billing page shows it:
     * the renewal it happens on, and the monthly price of the tier (null when
     * the tier is unknown). Null when no switch is to come.
     *
     * @return array{switchesAt: string, price: float|null}|null
     */
    public function scheduledMonthlySwitch(User $user, Subscription $subscription): ?array
    {
        if (! $subscription->hasScheduledMonthlySwitch() || $subscription->onGracePeriod()) {
            return null;
        }

        $monthly = $this->otherPeriodOfTier($user, $subscription, 'year', 'monthly')[1] ?? null;

        return [
            'switchesAt' => $subscription->switches_to_monthly_at->toIso8601String(),
            'price' => $monthly === null ? null : (float) $monthly['price'],
        ];
    }

    /**
     * The plan a subscriber pays, when it bills over `$billingPeriod`, and the
     * plan of the same tier under `$otherPlanKey` (latam stays latam, a legacy
     * price moves to that tier's other period). Null when the plan or its
     * tier is unknown, it bills over another period, or the tier has no such
     * plan.
     *
     * @return array{0: array{price: float, billing_period: string}, 1: array<string, mixed>}|null
     */
    private function otherPeriodOfTier(User $user, Subscription $subscription, string $billingPeriod, string $otherPlanKey): ?array
    {
        $plan = $this->subscribedPlan->for($user, $subscription);
        $tier = $this->subscribedPlan->tierFor($user, $subscription);

        if ($plan === null || $tier === null || $plan['billing_period'] !== $billingPeriod) {
            return null;
        }

        $other = PriceTiers::configuredPlansFor($tier)[$otherPlanKey] ?? null;

        return $other === null ? null : [$plan, $other];
    }

    /**
     * The day the plan would stop if cancelled now: the trial end for a trial,
     * today inside a pause, the end of the paid period otherwise. Null when Stripe cannot say, and
     * the flow then talks about "the end of your billing period" instead.
     */
    public function endsAt(Subscription $subscription): ?string
    {
        // Inside a pause the plan is off already, and cancelling ends it today.
        if ($subscription->isPaused()) {
            return now()->toIso8601String();
        }

        return $this->nextChargeAt($subscription)?->toIso8601String();
    }

    /**
     * The next invoice: the trial end for a trial, the end of the paid period
     * otherwise.
     */
    private function nextChargeAt(Subscription $subscription): ?CarbonInterface
    {
        if ($subscription->onTrial()) {
            return $subscription->trial_ends_at;
        }

        $periodEnd = $this->stripeSubscription($subscription)?->items->data[0]->current_period_end ?? null;

        return $periodEnd === null ? null : Carbon::createFromTimestamp($periodEnd);
    }

    /**
     * How many invoices fall between now and the given day, starting with the
     * next charge and repeating every billing period.
     */
    private function invoicesWithin(Subscription $subscription, string $billingPeriod, CarbonInterface $until): int
    {
        $charge = $this->nextChargeAt($subscription);
        $interval = self::MONTHS_PER_INVOICE[$billingPeriod] ?? null;

        if ($charge === null || $interval === null) {
            return 0;
        }

        $invoices = 0;

        for ($charge = $charge->toImmutable(); $charge->lessThanOrEqualTo($until); $charge = $charge->addMonthsNoOverflow($interval)) {
            $invoices++;
        }

        return $invoices;
    }

    /**
     * Whether Stripe can be read and has no pause, no discount and no
     * subscription schedule on the subscription: what every offer that moves
     * a charge needs. A schedule would put its own phases back over the change.
     */
    private function isPlainInStripe(Subscription $subscription): bool
    {
        $stripeSubscription = $this->stripeSubscription($subscription);

        return $stripeSubscription !== null
            && empty($stripeSubscription->pause_collection)
            && empty($stripeSubscription->schedule)
            && ! $this->hasDiscount($subscription);
    }

    /**
     * Applying the coupon replaces every discount on the subscription, and a
     * founder's 100% off forever must never be traded for 30% off. Unknown
     * counts as having one: an offer we cannot check is not made.
     */
    private function hasDiscount(Subscription $subscription): bool
    {
        $stripeSubscription = $this->stripeSubscription($subscription);

        return $stripeSubscription === null || ! empty($stripeSubscription->discounts);
    }

    /**
     * One Stripe read per request, shared by the discount check and the period end.
     */
    private function stripeSubscription(Subscription $subscription): ?StripeSubscription
    {
        if (array_key_exists($subscription->stripe_id, $this->stripeSubscriptions)) {
            return $this->stripeSubscriptions[$subscription->stripe_id];
        }

        try {
            $stripeSubscription = $subscription->asStripeSubscription();
        } catch (ApiErrorException $exception) {
            report($exception);
            $stripeSubscription = null;
        }

        return $this->stripeSubscriptions[$subscription->stripe_id] = $stripeSubscription;
    }
}

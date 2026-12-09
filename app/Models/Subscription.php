<?php

namespace App\Models;

use Carbon\CarbonImmutable;
use Carbon\CarbonInterface;
use Laravel\Cashier\Subscription as CashierSubscription;
use Stripe\Exception\ApiErrorException;
use Stripe\Subscription as StripeSubscription;

/**
 * Cashier's subscription, plus the pause window (see
 * `App\Actions\Subscription\PauseSubscription`).
 *
 * Stripe pauses with `pause_collection`: the subscription stays `active` and
 * the invoices of the paused months are voided. Cashier therefore still calls
 * it subscribed, so whether the plan is on right now is read from the window
 * stored here, never from the Stripe status.
 *
 * `pause_resumes_at` is the renewal that ends the pause, the moment the plan
 * is charged again. Stripe is told to resume collecting a little before it
 * (`STRIPE_RESUME_AHEAD_MINUTES`), so that renewal is collected rather than
 * voided as one more paused month.
 *
 * `switches_to_monthly_at` is the renewal on which a yearly plan moves to the
 * monthly price (see `App\Actions\Subscription\ScheduleSwitchToMonthly`).
 *
 * @property ?CarbonInterface $pause_starts_at
 * @property ?CarbonInterface $pause_resumes_at
 * @property ?CarbonInterface $switches_to_monthly_at
 */
class Subscription extends CashierSubscription
{
    /** How long before the renewal that ends a pause Stripe collects again. */
    public const STRIPE_RESUME_AHEAD_MINUTES = 60;

    /**
     * The statuses of a subscription that is still being billed for its
     * renewals: `past_due` while Stripe retries one, `active` otherwise.
     *
     * @var list<string>
     */
    public const BILLING_STATUSES = [StripeSubscription::STATUS_PAST_DUE, StripeSubscription::STATUS_ACTIVE];

    /**
     * Only the pause window and the monthly switch: the rest are Cashier's own `$casts`, merged in.
     *
     * @return array<string, string>
     */
    protected function casts(): array
    {
        return [
            'pause_starts_at' => 'datetime',
            'pause_resumes_at' => 'datetime',
            'switches_to_monthly_at' => 'datetime',
        ];
    }

    /**
     * Whether the subscription is inside its paused window right now: past
     * the end of the period that was paid for, and not yet resumed. No plan
     * meanwhile. A pause with no end (only Stripe's dashboard sets one) lasts
     * until it is lifted.
     */
    public function isPaused(): bool
    {
        return $this->pause_starts_at !== null
            && $this->pause_starts_at->isPast()
            && ($this->pause_resumes_at === null || $this->pause_resumes_at->isFuture());
    }

    /**
     * Whether a pause is set and still to come: the user is in the period
     * they paid for, and keeps the plan until it ends.
     */
    public function hasScheduledPause(): bool
    {
        return $this->pause_starts_at !== null && $this->pause_starts_at->isFuture();
    }

    /**
     * Whether a pause is set at all, running or still to come.
     */
    public function hasPause(): bool
    {
        return $this->isPaused() || $this->hasScheduledPause();
    }

    /**
     * Whether a switch to monthly is on record: still to come, or in its
     * first monthly month, when its subscription schedule is still attached
     * and Stripe refuses some changes to the subscription.
     */
    public function hasMonthlySwitch(): bool
    {
        return $this->switches_to_monthly_at !== null;
    }

    /**
     * Whether the plan is set to move from yearly to monthly at a renewal
     * still to come.
     */
    public function hasScheduledMonthlySwitch(): bool
    {
        return $this->hasMonthlySwitch() && $this->switches_to_monthly_at->isFuture();
    }

    /**
     * The renewal a pause of so many months ends on, the way Stripe bills a
     * monthly plan: on the billing anchor's day of the month (the last day of
     * a shorter month) and at its time. A plan anchored on the 31st that last
     * renewed on February 28 renews on March 31, not March 28.
     */
    public static function renewalAfter(CarbonInterface $startsAt, int $months, ?CarbonInterface $billingAnchor = null): CarbonImmutable
    {
        $anchor = ($billingAnchor ?? $startsAt)->toImmutable()->utc();
        $month = $startsAt->toImmutable()->utc()->startOfMonth()->addMonthsNoOverflow($months);

        return $month
            ->setDay(min($anchor->day, $month->daysInMonth))
            ->setTime($anchor->hour, $anchor->minute, $anchor->second);
    }

    /**
     * The `resumes_at` Stripe is given for a pause ending on that renewal.
     */
    public static function stripeResumesAt(CarbonInterface $renewal): CarbonImmutable
    {
        return $renewal->toImmutable()->subMinutes(self::STRIPE_RESUME_AHEAD_MINUTES);
    }

    /**
     * Takes `past_due` or `active` from Stripe as it stands now.
     *
     * Cashier copies the status of every `customer.subscription.updated` in
     * the order they arrive, and Stripe does not deliver them in order: an
     * update sent before a renewal failed, landing after the one that moved
     * the subscription to `past_due`, sets it back to `active`. Any other
     * status is left to the events that bring it, so a cancellation is never
     * half-written here without the `ends_at` Cashier stores with it.
     *
     * @throws ApiErrorException
     */
    public function syncBillingStatusFromStripe(): void
    {
        $status = $this->asStripeSubscription()->status;

        if (in_array($status, self::BILLING_STATUSES, true) && $status !== $this->stripe_status) {
            $this->forceFill(['stripe_status' => $status])->save();
        }
    }
}

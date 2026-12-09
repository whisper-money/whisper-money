<?php

namespace App\Actions\Subscription;

use App\Models\Subscription;
use App\Services\Subscriptions\StripePriceIds;
use Carbon\CarbonImmutable;
use Stripe\Exception\ApiErrorException;
use Stripe\SubscriptionSchedule;

/**
 * Moves a yearly subscriber onto the monthly price of their tier at their next
 * renewal, the cancel flow's offer for "I'm not using it enough" on a yearly
 * plan: the year already paid for runs out untouched, and instead of being
 * charged another whole year they pay month by month and can stop any month.
 *
 * Stripe has no "change the price at the period end" on the subscription
 * itself, so the change is a subscription schedule built from it: the phase
 * running now (the yearly price until the period end), then one month of the
 * monthly price, after which the schedule releases the subscription and it
 * simply carries on monthly. Nothing is invoiced or prorated now; the first
 * monthly invoice is the renewal.
 *
 * While the schedule is attached Stripe refuses to change the subscription's
 * cancellation directly, so anything that does releases it first
 * (`ReleaseMonthlySwitch`).
 */
class ScheduleSwitchToMonthly
{
    public function __construct(private StripePriceIds $priceIds) {}

    /**
     * @param  array<string, mixed>  $monthlyPlan  What `CancellationOffers::monthlyPlanFor()` returned.
     * @return CarbonImmutable The renewal the plan moves to monthly on.
     *
     * @throws ApiErrorException
     */
    public function handle(Subscription $subscription, array $monthlyPlan): CarbonImmutable
    {
        $monthlyPrice = $this->priceIds->forLookupKey((string) $monthlyPlan['stripe_lookup_key']);
        $schedules = $subscription->owner->stripe()->subscriptionSchedules;
        $schedule = $schedules->create(['from_subscription' => $subscription->stripe_id]);
        $current = $schedule->phases[0];

        try {
            $schedules->update($schedule->id, [
                'end_behavior' => 'release',
                'phases' => [
                    [
                        'items' => [['price' => $subscription->stripe_price, 'quantity' => $subscription->quantity ?? 1]],
                        'start_date' => $current->start_date,
                        'end_date' => $current->end_date,
                    ],
                    [
                        'items' => [['price' => $monthlyPrice, 'quantity' => $subscription->quantity ?? 1]],
                        'duration' => ['interval' => 'month', 'interval_count' => 1],
                        'proration_behavior' => 'none',
                    ],
                ],
            ]);
        } catch (ApiErrorException $exception) {
            // A schedule left with only the phase running now would release
            // at the period end and renew yearly as before, but it would still
            // block a cancellation until then: take it off again.
            $this->releaseQuietly($subscription, $schedule);

            throw $exception;
        }

        $switchesAt = CarbonImmutable::createFromTimestamp($current->end_date);

        $subscription->forceFill(['switches_to_monthly_at' => $switchesAt])->save();

        return $switchesAt;
    }

    private function releaseQuietly(Subscription $subscription, SubscriptionSchedule $schedule): void
    {
        try {
            $subscription->owner->stripe()->subscriptionSchedules->release($schedule->id);
        } catch (ApiErrorException $exception) {
            report($exception);
        }
    }
}

<?php

namespace App\Actions\Subscription;

use App\Models\Subscription;
use App\Services\Subscriptions\StripePriceIds;
use Carbon\CarbonImmutable;
use Stripe\Exception\ApiErrorException;
use Stripe\SubscriptionSchedule;
use Throwable;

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
        $phase = $schedule->phases[0];
        $current = $phase->toArray();
        $switchesAt = CarbonImmutable::createFromTimestamp($phase->end_date);

        try {
            $schedules->update($schedule->id, [
                'end_behavior' => 'release',
                'phases' => [
                    [
                        ...$this->billingOf($current),
                        'start_date' => $phase->start_date,
                        'end_date' => $phase->end_date,
                    ],
                    [
                        ...$this->billingOf($current, $monthlyPrice),
                        'duration' => ['interval' => 'month', 'interval_count' => 1],
                        'proration_behavior' => 'none',
                    ],
                ],
            ]);

            $subscription->forceFill(['switches_to_monthly_at' => $switchesAt])->save();
        } catch (Throwable $exception) {
            // A schedule left half-built, or one the app has no record of,
            // would block a cancellation with nothing here to release it:
            // take it off again.
            $this->releaseQuietly($subscription, $schedule);

            throw $exception;
        }

        return $switchesAt;
    }

    /**
     * What a phase bills, copied from the phase running now: the phases sent
     * replace the schedule's, and anything left out (the VAT rates Cashier
     * puts on every subscription, above all) would be dropped from the
     * renewal. With a price, every item moves to it.
     *
     * @param  array<string, mixed>  $phase  One of the schedule's phases, as an array.
     * @return array<string, mixed>
     */
    private function billingOf(array $phase, ?string $price = null): array
    {
        $billing = [
            'items' => array_map(fn (array $item): array => [
                'price' => $price ?? $this->idOf($item['price']),
                'quantity' => $item['quantity'] ?? 1,
                'tax_rates' => array_map($this->idOf(...), $item['tax_rates'] ?? []),
            ], $phase['items']),
            'default_tax_rates' => array_map($this->idOf(...), $phase['default_tax_rates'] ?? []),
        ];

        if ($phase['automatic_tax']['enabled'] ?? false) {
            $billing['automatic_tax'] = ['enabled' => true];
        }

        return $billing;
    }

    /**
     * A Stripe reference, expanded or not.
     *
     * @param  string|array{id: string}  $reference
     */
    private function idOf(string|array $reference): string
    {
        return is_string($reference) ? $reference : (string) $reference['id'];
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
